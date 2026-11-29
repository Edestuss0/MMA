package cabi

import (
	"fmt"
	"log"
	"runtime"
	"sync"
	"sync/atomic"
	"unsafe"

	"github.com/ebitengine/purego"
)

type routeRegistration struct {
	api     *nativeAPI
	handler RouteHandler
}

type channelRegistration struct {
	api     *nativeAPI
	handler ChannelHandler
}

// callbackMap is immutable after publication. Registrations are added and
// removed only during server setup/teardown, while callbacks perform a lookup
// for every request. An atomic snapshot keeps the hot read path lock-free.
type callbackMap map[uintptr]any

type callbackRegistry struct {
	next     atomic.Uint64
	writeMu  sync.Mutex
	snapshot atomic.Pointer[callbackMap]
}

var callbackTable callbackRegistry

func init() {
	empty := make(callbackMap)
	callbackTable.snapshot.Store(&empty)
}

func keepCallback(callback any) uintptr {
	callbackTable.writeMu.Lock()
	defer callbackTable.writeMu.Unlock()

	current := callbackTable.snapshot.Load()
	for {
		n := callbackTable.next.Add(1)
		id := uintptr(n)
		if n == 0 || id == 0 || uint64(id) != n {
			continue
		}
		if _, exists := (*current)[id]; exists {
			continue
		}

		next := make(callbackMap, len(*current)+1)
		for key, value := range *current {
			next[key] = value
		}
		next[id] = callback
		callbackTable.snapshot.Store(&next)
		return id
	}
}

func releaseCallback(id uintptr) {
	if id == 0 {
		return
	}

	callbackTable.writeMu.Lock()
	defer callbackTable.writeMu.Unlock()

	current := callbackTable.snapshot.Load()
	if current == nil {
		return
	}
	if _, exists := (*current)[id]; !exists {
		return
	}

	next := make(callbackMap, len(*current)-1)
	for key, value := range *current {
		if key != id {
			next[key] = value
		}
	}
	callbackTable.snapshot.Store(&next)
}

func callbackByID(id uintptr) (any, bool) {
	if id == 0 {
		return nil, false
	}
	current := callbackTable.snapshot.Load()
	if current == nil {
		return nil, false
	}
	value, ok := (*current)[id]
	return value, ok
}

func readNativeRequestInfo(api *nativeAPI, request unsafe.Pointer) (nativeRequestInfo, error) {
	if request == nil {
		return nativeRequestInfo{}, ErrInvalidArgument
	}
	var info nativeRequestInfo
	if err := statusError(api.requestGetInfo(request, unsafe.Pointer(&info))); err != nil {
		return nativeRequestInfo{}, err
	}
	runtime.KeepAlive(&info)
	return info, nil
}

func requestFromNative(api *nativeAPI, request unsafe.Pointer) (*Request, error) {
	info, err := readNativeRequestInfo(api, request)
	if err != nil {
		return nil, err
	}
	return requestFromNativeInfo(api, request, info)
}

type nativeOptionView struct {
	keyPointer   unsafe.Pointer
	keyLength    uintptr
	valuePointer unsafe.Pointer
	valueLength  uintptr
}

func requestFromNativeInfo(api *nativeAPI, request unsafe.Pointer, info nativeRequestInfo) (*Request, error) {
	var nativeCount uintptr
	if err := statusError(api.requestOptionCount(request, unsafe.Pointer(&nativeCount))); err != nil {
		return nil, err
	}
	count, err := nativeSizeToInt(nativeCount)
	if err != nil || count > 255 {
		return nil, ErrInvalidArgument
	}

	// Collect borrowed slices first, then copy request bytes into one owned
	// allocation. Most requests have only a handful of options, so keep their
	// metadata on the stack and allocate only for unusually large option sets.
	var inlineViews [8]nativeOptionView
	var views []nativeOptionView
	if count <= len(inlineViews) {
		views = inlineViews[:count]
	} else {
		views = make([]nativeOptionView, count)
	}
	for index := range views {
		view := nativeOptionView{}
		if err := statusError(api.requestOptionAt(
			request,
			uintptr(index),
			unsafe.Pointer(&view.keyPointer),
			unsafe.Pointer(&view.keyLength),
			unsafe.Pointer(&view.valuePointer),
			unsafe.Pointer(&view.valueLength),
		)); err != nil {
			return nil, err
		}
		views[index] = view
	}

	payload, route, options, requestStorage, err := copyNativeRequestData(
		info.payload,
		info.payloadLen,
		info.route,
		info.routeLen,
		views,
	)
	if err != nil {
		return nil, err
	}

	result := &Request{
		Opcode:  RequestOpcode(info.opcode),
		Version: info.version,
		ReqID:   info.requestID,
		Route:   route,
		Options: options,
		Payload: payload,
	}
	// Payload and all strings refer to disjoint ranges of requestStorage.
	// Strings retain their backing allocation after this function returns;
	// Payload is a bounded mutable slice into the same allocation.
	runtime.KeepAlive(requestStorage)
	return result, nil
}

func copyNativeRequestStrings(
	routePointer unsafe.Pointer,
	routeLength uintptr,
	views []nativeOptionView,
) (string, []Option, []byte, error) {
	_, route, options, storage, err := copyNativeRequestData(
		nil, 0, routePointer, routeLength, views,
	)
	return route, options, storage, err
}

// copyNativeRequestData copies all native-owned request bytes into one Go
// allocation. Payload is exposed as a bounded mutable []byte; route and
// option fields are immutable strings over disjoint ranges of that allocation.
func copyNativeRequestData(
	payloadPointer unsafe.Pointer,
	payloadLength uintptr,
	routePointer unsafe.Pointer,
	routeLength uintptr,
	views []nativeOptionView,
) ([]byte, string, []Option, []byte, error) {
	payloadSize, err := nativeSizeToInt(payloadLength)
	if err != nil {
		return nil, "", nil, nil, err
	}
	routeSize, err := nativeSizeToInt(routeLength)
	if err != nil {
		return nil, "", nil, nil, err
	}

	maxInt := int(^uint(0) >> 1)
	total := payloadSize
	if routeSize > maxInt-total {
		return nil, "", nil, nil, ErrInvalidArgument
	}
	total += routeSize
	addSize := func(size uintptr) error {
		n, err := nativeSizeToInt(size)
		if err != nil {
			return err
		}
		if n > maxInt-total {
			return ErrInvalidArgument
		}
		total += n
		return nil
	}
	for _, view := range views {
		if err := addSize(view.keyLength); err != nil {
			return nil, "", nil, nil, err
		}
		if err := addSize(view.valueLength); err != nil {
			return nil, "", nil, nil, err
		}
	}

	storage := make([]byte, total)
	if payloadSize > 0 {
		if payloadPointer == nil {
			return nil, "", nil, nil, ErrInvalidArgument
		}
		copy(storage[:payloadSize], unsafe.Slice((*byte)(payloadPointer), payloadSize))
	}
	payload := storage[:payloadSize:payloadSize]
	cursor := payloadSize
	copyField := func(pointer unsafe.Pointer, size uintptr) (string, error) {
		n, err := nativeSizeToInt(size)
		if err != nil {
			return "", err
		}
		if n == 0 {
			return "", nil
		}
		if pointer == nil || n > len(storage)-cursor {
			return "", ErrInvalidArgument
		}

		field := storage[cursor : cursor+n]
		copy(field, unsafe.Slice((*byte)(pointer), n))
		value := unsafe.String(unsafe.SliceData(field), n)
		cursor += n
		return value, nil
	}

	route, err := copyField(routePointer, routeLength)
	if err != nil {
		return nil, "", nil, nil, err
	}
	options := make([]Option, len(views))
	for index, view := range views {
		key, err := copyField(view.keyPointer, view.keyLength)
		if err != nil {
			return nil, "", nil, nil, err
		}
		value, err := copyField(view.valuePointer, view.valueLength)
		if err != nil {
			return nil, "", nil, nil, err
		}
		options[index] = Option{Key: key, Value: value}
	}
	return payload, route, options, storage, nil
}

func copyNativeBytes(pointer unsafe.Pointer, size uintptr) ([]byte, error) {
	n, err := nativeSizeToInt(size)
	if err != nil {
		return nil, err
	}
	if n == 0 {
		return nil, nil
	}
	if pointer == nil {
		return nil, ErrInvalidArgument
	}
	result := make([]byte, n)
	copy(result, unsafe.Slice((*byte)(pointer), n))
	return result, nil
}

func nativeSizeToInt(size uintptr) (int, error) {
	maxInt := uintptr(^uint(0) >> 1)
	if size > maxInt {
		return 0, fmt.Errorf("native size_t value does not fit into Go int")
	}
	return int(size), nil
}

// nativeRouteCallback is the purego callback trampoline.
//
// purego's Windows callback implementation requires exactly one uintptr-sized
// result. The Rust C ABI declares MMA_RouteCallback as returning void, so Rust
// ignores this zero return value. Keep the ABI adapter separate from the Go
// callback implementation so the native-facing signature stays minimal.
func nativeRouteCallback(_ purego.CDecl, request unsafe.Pointer, userData uintptr) uintptr {
	nativeRouteCallbackImpl(request, userData)
	return 0
}

// nativeRouteCallbackImpl performs the route callback work. It is deliberately
// a normal Go function (no ABI-specific return value).
func nativeRouteCallbackImpl(request unsafe.Pointer, userData uintptr) {
	defer func() {
		if recovered := recover(); recovered != nil {
			log.Printf("MMA Go route callback panic: %v", recovered)
		}
	}()
	if request == nil {
		log.Printf("MMA Go route callback received a nil request")
		return
	}

	value, found := callbackByID(userData)
	registration, valid := value.(routeRegistration)
	if !found || !valid || registration.api == nil || registration.handler == nil {
		log.Printf("MMA Go route callback registration %d is unavailable", userData)
		return
	}

	// Retain while still inside the native callback. Once retained, the Go
	// worker may safely inspect request buffers after Rust returns from C.
	if err := statusError(registration.api.requestRetain(request)); err != nil {
		log.Printf("MMA request retain failed: %v", err)
		return
	}

	go dispatchRoute(registration, request)
}

func dispatchRoute(registration routeRegistration, request unsafe.Pointer) {
	api := registration.api
	defer api.requestRelease(request)

	info, infoErr := readNativeRequestInfo(api, request)
	requestID := uint32(0)
	if infoErr == nil {
		requestID = info.requestID
	}

	var goRequest *Request
	requestErr := infoErr
	if requestErr == nil {
		goRequest, requestErr = requestFromNativeInfo(api, request, info)
	}

	response := api.responseNew(requestID)
	if response == nil {
		log.Printf("MMA could not allocate a response for request %d", requestID)
		return
	}
	builder := &ResponseBuilder{api: api, response: response}
	responseOwned := true
	defer func() {
		if responseOwned {
			api.responseDestroy(response)
		}
		builder.response = nil
	}()

	if requestErr != nil {
		_ = builder.SetStatus(StatusBadRequest)
		_ = builder.SetPayload([]byte("Invalid request"))
		completeNativeResponse(api, request, response, &responseOwned)
		return
	}

	if isNativeRequestCancelled(api, request) {
		return
	}

	if err := invokeRouteHandler(registration.handler, goRequest, builder); err != nil {
		log.Printf("MMA Go route handler failed for %q: %v", goRequest.Route, err)
		_ = builder.SetStatus(StatusInternalError)
		_ = builder.SetPayload([]byte("Internal server error"))
	}

	completeNativeResponse(api, request, response, &responseOwned)
}

func invokeRouteHandler(handler RouteHandler, request *Request, response *ResponseBuilder) (err error) {
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("handler panic: %v", recovered)
		}
	}()
	return handler(request, response)
}

func completeNativeResponse(api *nativeAPI, request, response unsafe.Pointer, owned *bool) {
	status := api.requestComplete(request, response)
	if status == MMAInvalidArgument {
		// The C ABI explicitly leaves ownership with the caller only for
		// INVALID_ARGUMENT (for example, a non-response notification or a
		// mismatched request ID).
		api.responseDestroy(response)
		*owned = false
		log.Printf("MMA request completion rejected the response: %v", statusError(status))
		return
	}

	// For every other result the Rust ABI consumes the response, including
	// already-completed and cancelled requests.
	*owned = false
	if status != MMAOK && status != MMARequestAlreadyCompleted && status != MMARequestCancelled {
		log.Printf("MMA request completion failed: %v", statusError(status))
	}
}

func isNativeRequestCancelled(api *nativeAPI, request unsafe.Pointer) bool {
	var cancelled uint8
	if err := statusError(api.requestIsCancelled(request, unsafe.Pointer(&cancelled))); err != nil {
		return false
	}
	runtime.KeepAlive(&cancelled)
	return cancelled != 0
}

// nativeChannelCallback is the purego callback trampoline.
//
// purego's Windows callback implementation requires exactly one uintptr-sized
// result. The Rust C ABI declares MMA_ChannelCallback as returning void, so Rust
// ignores this zero return value.
func nativeChannelCallback(
	_ purego.CDecl,
	request unsafe.Pointer,
	connectionID uint32,
	userData uintptr,
) uintptr {
	nativeChannelCallbackImpl(request, connectionID, userData)
	return 0
}

// nativeChannelCallbackImpl copies request data and invokes the Go handler
// inline. This deliberately preserves the native per-connection ordering
// contract and avoids one goroutine allocation per channel message. Handlers
// must remain short/non-blocking; applications should enqueue heavy work into
// their own bounded worker pool.
func nativeChannelCallbackImpl(
	request unsafe.Pointer,
	connectionID uint32,
	userData uintptr,
) {
	defer func() {
		if recovered := recover(); recovered != nil {
			log.Printf("MMA Go channel callback panic: %v", recovered)
		}
	}()
	if request == nil {
		log.Printf("MMA Go channel callback received a nil request")
		return
	}

	value, found := callbackByID(userData)
	registration, valid := value.(channelRegistration)
	if !found || !valid || registration.api == nil || registration.handler == nil {
		log.Printf("MMA Go channel callback registration %d is unavailable", userData)
		return
	}

	goRequest, err := requestFromNative(registration.api, request)
	if err != nil {
		log.Printf("MMA channel request decoding failed: %v", err)
		return
	}
	if err := invokeChannelHandler(registration.handler, goRequest, connectionID); err != nil {
		log.Printf("MMA Go channel handler failed for connection %d: %v", connectionID, err)
	}
}

func invokeChannelHandler(handler ChannelHandler, request *Request, connectionID uint32) (err error) {
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("handler panic: %v", recovered)
		}
	}()
	return handler(request, connectionID)
}

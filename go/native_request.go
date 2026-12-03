package cabi

import (
	"fmt"
	"log"
	"sync"
	"sync/atomic"
	"unsafe"

	"github.com/ebitengine/purego"
)

type callbackEntry struct {
	api          *nativeAPI
	route        RouteHandler
	channel      ChannelHandler
	asyncChannel bool
}

// Callback slots are process-global because Rust stores an integer user_data
// token. The request path performs only a bounds check and one atomic load.
// Slots are released only after native server destruction has joined callbacks.
const callbackSlotCount = 1 << 16

var (
	callbackSlots    [callbackSlotCount]atomic.Pointer[callbackEntry]
	callbackRegistry struct {
		sync.Mutex
		next uintptr
		free []uintptr
	}
)

func keepCallback(entry callbackEntry) uintptr {
	callbackRegistry.Lock()
	defer callbackRegistry.Unlock()

	var id uintptr
	if n := len(callbackRegistry.free); n != 0 {
		last := n - 1
		id = callbackRegistry.free[last]
		callbackRegistry.free = callbackRegistry.free[:last]
	} else {
		if callbackRegistry.next >= callbackSlotCount-1 {
			return 0
		}
		callbackRegistry.next++
		id = callbackRegistry.next
	}

	stored := new(callbackEntry)
	*stored = entry
	callbackSlots[id].Store(stored)
	return id
}

// releaseCallback may be called only after the native server has joined every
// registered callback. A callback that already loaded the pointer keeps its
// entry alive through its local reference.
func releaseCallback(id uintptr) {
	if id == 0 || id >= callbackSlotCount {
		return
	}
	callbackRegistry.Lock()
	if callbackSlots[id].Swap(nil) != nil {
		callbackRegistry.free = append(callbackRegistry.free, id)
	}
	callbackRegistry.Unlock()
}

func callbackByID(id uintptr) (*callbackEntry, bool) {
	if id == 0 || id >= callbackSlotCount {
		return nil, false
	}
	entry := callbackSlots[id].Load()
	return entry, entry != nil
}

// requestStorage owns all Go-side scratch used by one callback. Options 0..8
// use inline storage; larger lists reuse the overflow slice. The request itself
// is represented by one RequestInfo structure.
type requestStorage struct {
	response        ResponseBuilder
	info            RequestInfo
	inlineOptions   [8]Option
	overflowOptions []Option
	optionCount     uint8
}

var requestStoragePool = sync.Pool{
	New: func() any { return new(requestStorage) },
}

func getRequestStorage() *requestStorage {
	storage := requestStoragePool.Get().(*requestStorage)
	storage.info = RequestInfo{}
	storage.optionCount = 0
	storage.overflowOptions = storage.overflowOptions[:0]
	storage.response.resetForReuse()
	return storage
}

func putRequestStorage(storage *requestStorage) {
	if storage == nil {
		return
	}
	count := int(storage.optionCount)
	if count <= len(storage.inlineOptions) {
		clear(storage.inlineOptions[:count])
	} else {
		clear(storage.overflowOptions[:count])
	}
	storage.info = RequestInfo{}
	storage.optionCount = 0
	storage.overflowOptions = storage.overflowOptions[:0]
	storage.response.resetForReuse()
	requestStoragePool.Put(storage)
}

func (storage *requestStorage) optionsFor(count int) []Option {
	if count == 0 {
		storage.optionCount = 0
		return nil
	}
	storage.optionCount = uint8(count) // request descriptor validation caps this at 255
	if count <= len(storage.inlineOptions) {
		return storage.inlineOptions[:count]
	}
	if cap(storage.overflowOptions) < count {
		storage.overflowOptions = make([]Option, count)
	} else {
		storage.overflowOptions = storage.overflowOptions[:count]
	}
	return storage.overflowOptions
}

// requestInfoFromNative reads the single request descriptor. Payload is exposed as
// a borrowed []byte slice without copying; route and option strings are also
// views into native storage. The caller must keep the callback active and must
// not retain this RequestInfo unless it first calls Clone.
func requestInfoFromNative(pointer unsafe.Pointer, storage *requestStorage) (*RequestInfo, error) {
	if pointer == nil || storage == nil {
		return nil, ErrInvalidArgument
	}
	info := (*nativeRequestInfo)(pointer)

	routeLen, err := nativeSizeToInt(info.routeLen)
	if err != nil || routeLen > 255 {
		return nil, ErrInvalidArgument
	}
	payloadLen, err := nativeSizeToInt(info.payloadLen)
	if err != nil {
		return nil, ErrInvalidArgument
	}
	optionCount, err := nativeSizeToInt(info.optionsCount)
	if err != nil || optionCount > 255 {
		return nil, ErrInvalidArgument
	}
	if (routeLen != 0 && info.route == nil) ||
		(payloadLen != 0 && info.payload == nil) ||
		(optionCount != 0 && info.options == nil) {
		return nil, ErrInvalidArgument
	}

	var route string
	if routeLen != 0 {
		route = unsafe.String((*byte)(info.route), routeLen)
	}

	var payload []byte
	if payloadLen != 0 {
		payload = unsafe.Slice((*byte)(info.payload), payloadLen)
	}

	var options []Option
	if optionCount != 0 {
		views := unsafe.Slice((*nativeOptionInfo)(info.options), optionCount)
		options = storage.optionsFor(optionCount)
		for i, view := range views {
			keyLen, keyErr := nativeSizeToInt(view.keyLength)
			valueLen, valueErr := nativeSizeToInt(view.valueLength)
			if keyErr != nil || valueErr != nil ||
				(keyLen != 0 && view.keyPointer == nil) ||
				(valueLen != 0 && view.valuePointer == nil) {
				return nil, ErrInvalidArgument
			}

			var key, value string
			if keyLen != 0 {
				key = unsafe.String((*byte)(view.keyPointer), keyLen)
			}
			if valueLen != 0 {
				value = unsafe.String((*byte)(view.valuePointer), valueLen)
			}
			options[i] = Option{Key: key, Value: value}
		}
	}

	storage.info = RequestInfo{
		ReqID:   info.requestID,
		Opcode:  RequestOpcode(info.opcode),
		Version: info.version,
		Route:   route,
		Payload: payload,
		Options: options,
	}
	return &storage.info, nil
}

func nativeSizeToInt(size uintptr) (int, error) {
	if size > uintptr(^uint(0)>>1) {
		return 0, ErrInvalidArgument
	}
	return int(size), nil
}

func nativeRouteCallback(_ purego.CDecl, completionToken unsafe.Pointer, info unsafe.Pointer, userData uintptr) uintptr {
	nativeRouteCallbackImpl(completionToken, info, userData)
	return 0
}

func nativeRouteCallbackImpl(requestToken, infoPointer unsafe.Pointer, userData uintptr) {
	entry, found := callbackByID(userData)
	if !found || entry.api == nil || entry.route == nil || requestToken == nil {
		return
	}

	storage := getRequestStorage()
	builder := &storage.response
	completionAttempted := false
	defer func() {
		if recovered := recover(); recovered != nil {
			if !completionAttempted {
				_ = builder.SetStatus(StatusInternalError)
				_ = builder.SetPayload(internalServerErrorPayload)
				completionAttempted = true
				completeRoute(entry.api, requestToken, builder)
			}
			log.Printf("MMA Go route callback panic: %v", recovered)
		}
		putRequestStorage(storage)
	}()

	if infoPointer == nil {
		_ = builder.SetStatus(StatusInternalError)
		_ = builder.SetPayload(invalidRequestPayload)
	} else {
		nativeInfo := (*nativeRequestInfo)(infoPointer)
		builder.setNativeRequestPayload(nativeInfo.payload, nativeInfo.payloadLen)

		request, err := requestInfoFromNative(infoPointer, storage)
		if err != nil {
			_ = builder.SetStatus(StatusBadRequest)
			_ = builder.SetPayload(invalidRequestPayload)
		} else if err := invokeRouteHandler(entry.route, request, builder); err != nil {
			log.Printf("MMA Go route handler failed for %q: %v", request.Route, err)
			_ = builder.SetStatus(StatusInternalError)
			_ = builder.SetPayload(internalServerErrorPayload)
		}
	}

	completionAttempted = true
	completeRoute(entry.api, requestToken, builder)
}

func nativeChannelCallback(_ purego.CDecl, info unsafe.Pointer, connectionID uint32, userData uintptr) uintptr {
	nativeChannelCallbackImpl(info, connectionID, userData)
	return 0
}

func nativeChannelCallbackImpl(infoPointer unsafe.Pointer, connectionID uint32, userData uintptr) {
	entry, found := callbackByID(userData)
	if !found || entry.channel == nil || infoPointer == nil {
		return
	}

	storage := getRequestStorage()
	defer func() {
		if recovered := recover(); recovered != nil {
			log.Printf("MMA Go channel callback panic: %v", recovered)
		}
		putRequestStorage(storage)
	}()

	request, err := requestInfoFromNative(infoPointer, storage)
	if err != nil {
		log.Printf("MMA Go channel request descriptor invalid: %v", err)
		return
	}

	if entry.asyncChannel {
		owned := request.Clone()
		handler := entry.channel
		go func() {
			if err := invokeChannelHandler(handler, owned, connectionID); err != nil {
				log.Printf("MMA Go async channel handler failed: %v", err)
			}
		}()
		return
	}

	if err := invokeChannelHandler(entry.channel, request, connectionID); err != nil {
		log.Printf("MMA Go channel handler failed: %v", err)
	}
}

func invokeRouteHandler(handler RouteHandler, request *RequestInfo, response *ResponseBuilder) (err error) {
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("handler panic: %v", recovered)
		}
	}()
	return handler(request, response)
}

func invokeChannelHandler(handler ChannelHandler, request *RequestInfo, connectionID uint32) (err error) {
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("handler panic: %v", recovered)
		}
	}()
	return handler(request, connectionID)
}

var (
	invalidRequestPayload      = []byte("Invalid request")
	internalServerErrorPayload = []byte("Internal server error")
)

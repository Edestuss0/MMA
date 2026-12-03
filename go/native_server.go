package cabi

import (
	"errors"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"unicode/utf8"
	"unsafe"
)

// Server owns an MMA_Server allocated by the Rust shared library.
type Server struct {
	mu          sync.Mutex
	lifecycleMu sync.Mutex
	api         *nativeAPI
	ptr         unsafe.Pointer
	handles     []uintptr
	started     bool
	stopping    bool
	tlsConfig   *TLSConfig
}

// NewServer creates a server without TLS. Its public signature is unchanged
// from the current MMA ABI.
func NewServer(config ServerConfig) (*Server, error) {
	return newServer(config, nil)
}

// NewServerWithTLS creates a server with TLS. It is additive and does not
// change the existing ServerConfig layout or NewServer signature.
func NewServerWithTLS(config ServerConfig, tls TLSConfig) (*Server, error) {
	return newServer(config, &tls)
}

func newServer(config ServerConfig, tls *TLSConfig) (*Server, error) {
	api, err := getNativeAPI()
	if err != nil {
		return nil, err
	}

	nativeConfig, bindIP, nativeTLS, certificatePath, keyPath, err := buildNativeConfig(config, tls)
	if err != nil {
		return nil, err
	}
	var pointer unsafe.Pointer
	status := api.serverCreate(unsafe.Pointer(&nativeConfig), unsafe.Pointer(&pointer))
	keepNativeConfigAlive(&nativeConfig, bindIP, nativeTLS, certificatePath, keyPath)
	if err := statusError(status); err != nil {
		return nil, err
	}
	if pointer == nil {
		return nil, errors.New("mma_server_create returned a nil pointer")
	}

	server := &Server{
		api:       api,
		ptr:       pointer,
		tlsConfig: cloneTLSConfig(tls),
	}
	runtime.SetFinalizer(server, (*Server).finalize)
	return server, nil
}

func cloneTLSConfig(config *TLSConfig) *TLSConfig {
	if config == nil {
		return nil
	}
	copy := *config
	return &copy
}

func (s *Server) finalize() { _ = s.Close() }

// RegisterRoute registers a synchronous one-shot route. Its handler executes
// on a Tokio worker and must be short/non-blocking. RequestInfo is borrowed and
// callback-scoped; call Clone before retaining it or starting a goroutine.
func (s *Server) RegisterRoute(route string, handler RouteHandler) error {
	if s == nil {
		return ErrClosed
	}
	if handler == nil || !validRoute(route) {
		return ErrInvalidArgument
	}
	id := keepCallback(callbackEntry{api: s.api, route: handler})
	if id == 0 {
		return ErrCallbackRegistryFull
	}
	return s.registerCallbackRoute(route, id, true)
}

// Handle is the concise alias for RegisterRoute.
func (s *Server) Handle(route string, handler RouteHandler) error {
	return s.RegisterRoute(route, handler)
}

// RegisterChannelHandler registers a synchronous channel handler. RequestInfo
// is borrowed and callback-scoped; handlers must not block the Tokio worker.
func (s *Server) RegisterChannelHandler(route string, handler ChannelHandler) error {
	if s == nil {
		return ErrClosed
	}
	if handler == nil || !validRoute(route) {
		return ErrInvalidArgument
	}
	id := keepCallback(callbackEntry{api: s.api, channel: handler})
	if id == 0 {
		return ErrCallbackRegistryFull
	}
	return s.registerCallbackRoute(route, id, false)
}

// RegisterAsyncChannelHandler copies the RequestInfo once and invokes the
// handler on a Go goroutine. The handler receives owned data and may retain it.
func (s *Server) RegisterAsyncChannelHandler(route string, handler ChannelHandler) error {
	if s == nil {
		return ErrClosed
	}
	if handler == nil || !validRoute(route) {
		return ErrInvalidArgument
	}
	id := keepCallback(callbackEntry{api: s.api, channel: handler, asyncChannel: true})
	if id == 0 {
		return ErrCallbackRegistryFull
	}
	return s.registerCallbackRoute(route, id, false)
}

func validRoute(route string) bool {
	return len(route) > 0 && len(route) <= 255 && utf8.ValidString(route) && strings.IndexByte(route, 0) < 0
}

func (s *Server) registerCallbackRoute(route string, id uintptr, isRoute bool) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		releaseCallback(id)
		return ErrClosed
	}
	if s.stopping {
		releaseCallback(id)
		return ErrServer
	}

	var status int32
	if isRoute {
		status = s.api.serverRegisterRoute(s.ptr, stringDataPointer(route), uintptr(len(route)), s.api.routeCallback, id)
	} else {
		status = s.api.serverRegisterChannel(s.ptr, stringDataPointer(route), uintptr(len(route)), s.api.channelCallback, id)
	}
	runtime.KeepAlive(route)
	if err := statusError(status); err != nil {
		releaseCallback(id)
		return err
	}
	s.handles = append(s.handles, id)
	return nil
}

// RegisterOnChannelConnectHandler registers a callback for channel-connect
// notifications. The callback has the same public shape as ChannelHandler.
func (s *Server) RegisterOnChannelConnectHandler(handler ChannelHandler) error {
	return s.registerLifecycleHandler(handler, true, false)
}

func (s *Server) RegisterOnChannelDisconnectHandler(handler ChannelHandler) error {
	return s.registerLifecycleHandler(handler, false, false)
}

func (s *Server) RegisterOnChannelConnectAsyncHandler(handler ChannelHandler) error {
	return s.registerLifecycleHandler(handler, true, true)
}

func (s *Server) RegisterOnChannelDisconnectAsyncHandler(handler ChannelHandler) error {
	return s.registerLifecycleHandler(handler, false, true)
}

func (s *Server) registerLifecycleHandler(handler ChannelHandler, onConnect, asynchronous bool) error {
	if s == nil {
		return ErrClosed
	}
	if handler == nil {
		return ErrInvalidArgument
	}
	id := keepCallback(callbackEntry{api: s.api, channel: handler, asyncChannel: asynchronous})
	if id == 0 {
		return ErrCallbackRegistryFull
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		releaseCallback(id)
		return ErrClosed
	}
	if s.stopping {
		releaseCallback(id)
		return ErrServer
	}

	var status int32
	if onConnect {
		status = s.api.serverRegisterConnect(s.ptr, s.api.channelCallback, id)
	} else {
		status = s.api.serverRegisterDisconnect(s.ptr, s.api.channelCallback, id)
	}
	if err := statusError(status); err != nil {
		releaseCallback(id)
		return err
	}
	s.handles = append(s.handles, id)
	return nil
}

func (s *Server) Start() error {
	if s == nil {
		return ErrClosed
	}
	s.lifecycleMu.Lock()
	defer s.lifecycleMu.Unlock()

	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		return ErrClosed
	}
	if s.started {
		return &StatusError{Code: MMAServerAlreadyStarted, Message: "server is already started"}
	}
	if err := statusError(s.api.serverStart(s.ptr)); err != nil {
		return err
	}
	s.started = true
	return nil
}

// BoundPort returns the listener port reported by the native server.
func (s *Server) BoundPort() (uint16, error) {
	if s == nil {
		return 0, ErrClosed
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		return 0, ErrClosed
	}
	if s.stopping {
		return 0, ErrServer
	}
	var port uint16
	if err := statusError(s.api.serverLocalPort(s.ptr, unsafe.Pointer(&port))); err != nil {
		return 0, err
	}
	runtime.KeepAlive(&port)
	return port, nil
}

// GetHandle returns a separately owned native handle for channel sends and
// configuration updates. Call it only after Start has returned successfully.
func (s *Server) GetHandle() (*ServerHandle, error) {
	if s == nil {
		return nil, ErrClosed
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.ptr == nil {
		return nil, ErrClosed
	}
	if s.stopping {
		return nil, ErrServer
	}
	var pointer unsafe.Pointer
	if err := statusError(s.api.serverGetHandle(s.ptr, unsafe.Pointer(&pointer))); err != nil {
		return nil, err
	}
	if pointer == nil {
		return nil, errors.New("mma_server_get_handle returned a nil pointer")
	}
	handle := &ServerHandle{
		api:       s.api,
		tlsConfig: cloneTLSConfig(s.tlsConfig),
	}
	handle.ptr.Store((*byte)(pointer))
	runtime.SetFinalizer(handle, (*ServerHandle).finalize)
	return handle, nil
}

// Stop requests native server shutdown but keeps the wrapper allocated until
// Close. Call Stop from an application-owned goroutine, not from a route or
// channel handler; callback-context shutdown cannot synchronously join the
// runtime thread.
func (s *Server) Stop() error {
	if s == nil {
		return nil
	}
	s.lifecycleMu.Lock()
	defer s.lifecycleMu.Unlock()

	s.mu.Lock()
	pointer := s.ptr
	if pointer == nil || !s.started {
		s.mu.Unlock()
		return nil
	}
	s.stopping = true
	s.mu.Unlock()

	err := statusError(s.api.serverStop(pointer))
	s.mu.Lock()
	s.stopping = false
	s.mu.Unlock()
	return err
}

// Close destroys the native server and then releases callback registrations.
// Do not call Close from a route or channel handler: the native runtime may be
// waiting for that callback to return before it can finish shutdown.
func (s *Server) Close() error {
	if s == nil {
		return nil
	}
	s.lifecycleMu.Lock()
	defer s.lifecycleMu.Unlock()

	s.mu.Lock()
	pointer := s.ptr
	if pointer == nil {
		s.mu.Unlock()
		runtime.SetFinalizer(s, nil)
		return nil
	}
	s.stopping = true
	s.mu.Unlock()

	// The checked entry point refuses self-destruction from a native callback.
	// In that case keep both the pointer and callback registrations intact so
	// the caller can close the server later from an external goroutine.
	if err := statusError(s.api.serverDestroyChecked(pointer)); err != nil {
		s.mu.Lock()
		s.stopping = false
		s.mu.Unlock()
		return err
	}

	s.mu.Lock()
	s.ptr = nil
	s.stopping = false
	handles := s.handles
	s.handles = nil
	s.mu.Unlock()
	runtime.SetFinalizer(s, nil)
	for _, id := range handles {
		releaseCallback(id)
	}
	return nil
}

type channelSendScratch struct {
	info        nativeResponseInfo
	overflow    []nativeOptionInfo
	inline      [8]nativeOptionInfo
	optionCount uint8
}

var channelSendScratchPool = sync.Pool{
	New: func() any { return new(channelSendScratch) },
}

func getChannelSendScratch() *channelSendScratch {
	s := channelSendScratchPool.Get().(*channelSendScratch)
	s.info = nativeResponseInfo{}
	s.optionCount = 0
	s.overflow = s.overflow[:0]
	return s
}

func putChannelSendScratch(s *channelSendScratch) {
	if s == nil {
		return
	}
	count := int(s.optionCount)
	if count <= len(s.inline) {
		clear(s.inline[:count])
	} else {
		clear(s.overflow[:count])
	}
	s.optionCount = 0
	s.overflow = s.overflow[:0]
	s.info = nativeResponseInfo{}
	channelSendScratchPool.Put(s)
}

// ServerHandle is independently owned by the native server runtime.
// Concurrent operations are supported. Close must not race with operations;
// this is the native C ABI ownership contract and keeps the send hot path free
// of a per-call mutex.
type ServerHandle struct {
	api       *nativeAPI
	ptr       atomic.Pointer[byte]
	tlsConfig *TLSConfig
}

func (h *ServerHandle) finalize() { _ = h.Close() }

func (h *ServerHandle) Close() error {
	if h == nil {
		return nil
	}
	pointer := unsafe.Pointer(h.ptr.Swap(nil))
	runtime.SetFinalizer(h, nil)
	if pointer != nil {
		h.api.serverHandleDestroy(pointer)
	}
	return nil
}

// SendToChannel sends a message to an established channel connection. A
// connectionID of zero broadcasts according to the native C ABI contract.
// Concurrent sends are supported. Close must not race with an operation; this
// follows the native handle ownership contract and avoids a per-send mutex.
func (h *ServerHandle) SendToChannel(connectionID uint32, message Response) error {
	if h == nil {
		return ErrClosed
	}
	pointer := unsafe.Pointer(h.ptr.Load())
	if pointer == nil {
		return ErrClosed
	}
	scratch := getChannelSendScratch()
	defer putChannelSendScratch(scratch)
	info, options, err := makeNativeResponseInfo(message.Opcode, message.Payload, message.Options, &scratch.inline, &scratch.overflow)
	if err != nil {
		return err
	}
	scratch.info = info
	scratch.optionCount = uint8(len(options))
	status := h.api.serverHandleSendToChannel(pointer, connectionID, message.ReqID, unsafe.Pointer(&scratch.info))
	runtime.KeepAlive(message.Payload)
	runtime.KeepAlive(message.Options)
	runtime.KeepAlive(options)
	runtime.KeepAlive(scratch)
	runtime.KeepAlive(h)
	return statusError(status)
}

// ChangeConfig applies a configuration update while preserving the handle's
// current TLS settings.
func (h *ServerHandle) ChangeConfig(config ServerConfig) error {
	if h == nil {
		return ErrClosed
	}
	pointer := unsafe.Pointer(h.ptr.Load())
	if pointer == nil {
		return ErrClosed
	}
	err := h.changeConfigLocked(pointer, config, h.tlsConfig)
	runtime.KeepAlive(h)
	return err
}

func (h *ServerHandle) changeConfigLocked(pointer unsafe.Pointer, config ServerConfig, tls *TLSConfig) error {
	nativeConfig, bindIP, nativeTLS, certificatePath, keyPath, err := buildNativeConfig(config, tls)
	if err != nil {
		return err
	}
	err = statusError(h.api.serverHandleChangeConfig(pointer, unsafe.Pointer(&nativeConfig)))
	keepNativeConfigAlive(&nativeConfig, bindIP, nativeTLS, certificatePath, keyPath)
	runtime.KeepAlive(h)
	return err
}

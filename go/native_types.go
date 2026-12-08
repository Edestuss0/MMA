package cabi

import "unsafe"

// These types mirror the #[repr(C)] declarations in include/mma.h.
// Do not expose them from the public Go API.
type nativeBigBytesConfig struct {
	optionsLenOrder uint8
	payloadLenOrder uint8
	reqIDOrder      uint8
}

type nativeFramerConfig struct {
	maxMessageLength uint32
	opcodePos        uint8
	versionPos       uint8
	routeLenPos      uint8
	routeOrder       uint8
	payloadOrder     uint8
	optionsOrder     uint8
	optionsCountPos  uint8
	optionsKeyFirst  uint8
	headerLength     uint8
	bigBytesConfig   nativeBigBytesConfig
}

type nativeTLSConfig struct {
	certificatePath    unsafe.Pointer
	keyPath            unsafe.Pointer
	handshakeTimeoutMS uint64
}

type nativeLoggingConfig struct {
	queueCapacity uint16
	enabled       uint8
	level         uint8
	showTarget    uint8
	ansi          uint8
	lossy         uint8
}

type nativeServerConfig struct {
	bindIP           unsafe.Pointer
	tlsConfig        unsafe.Pointer
	drainTimeoutMS   uint64
	shutdownGraceMS  uint64
	requestTimeoutMS uint64
	writeTimeoutMS   uint64
	socketBackoffUS  uint64
	framer           nativeFramerConfig
	maxBatch         uint32
	maxInFlight      uint32
	maxConnections   uint32
	loggingConfig   nativeLoggingConfig
	port             uint16
}

// Request/response descriptors passed by the unified C ABI. Keep these exact
// field orders and offsets synchronized with include/mma.h.
type nativeOptionInfo struct {
	keyPointer   unsafe.Pointer
	valuePointer unsafe.Pointer
	keyLength    uint16
	valueLength  uint16
}

type nativeRequestInfo struct {
	route        unsafe.Pointer
	payload      unsafe.Pointer
	options      unsafe.Pointer
	payloadLen   uint32
	requestID    uint32
	routeLen     uint8
	opcode       uint8
	version      uint8
	optionsCount uint8
}

type nativeResponseInfo struct {
	route        unsafe.Pointer
	payload      unsafe.Pointer
	options      unsafe.Pointer
	payloadLen   uint32
	opcode       uint8
	route_len    uint8
	optionsCount uint8
}

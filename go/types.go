// Package cabi provides Go bindings for the MMA native C ABI.
//
// RequestInfo is the single public request representation. Synchronous
// callbacks receive a zero-copy, callback-scoped view; Clone creates an
// independently owned copy for work that outlives the callback.
package cabi

import (
	"time"
	"unsafe"
)

type RequestOpcode uint8

const (
	OpcodeChannel        RequestOpcode = 1
	OpcodeOnce           RequestOpcode = 2
	OpcodeChannelMessage RequestOpcode = 3
)

type ResponseOpcode uint8

const (
	StatusOK               ResponseOpcode = 1
	StatusBadRequest       ResponseOpcode = 2
	StatusUnauthorized     ResponseOpcode = 3
	StatusForbidden        ResponseOpcode = 4
	StatusNotFound         ResponseOpcode = 5
	StatusConflict         ResponseOpcode = 6
	StatusInternalError    ResponseOpcode = 7
	StatusMessage          ResponseOpcode = 8
	StatusShutdown         ResponseOpcode = 9
	StatusChannelConnected ResponseOpcode = 10
	StatusTimeout          ResponseOpcode = 11
)

type LogLevel uint8

const (
	LogLevelError LogLevel = 1
	LogLevelWarn  LogLevel = 2
	LogLevelInfo  LogLevel = 3
	LogLevelDebug LogLevel = 4
	LogLevelTrace LogLevel = 5
)

type Option struct {
	Key   string
	Value string
}

// RequestInfo describes one decoded MMA request.
//
// In synchronous route/channel handlers, Route, Options and Payload are
// callback-scoped views into Rust-owned request storage. Payload is []byte for
// direct binary processing, but MUST be treated as read-only and MUST NOT be
// retained after the callback returns. Clone before modifying or retaining it.
//
// RegisterAsyncChannelHandler passes an owned clone of this same type.
//
// Field order is intentional: the 4-byte ID and two 1-byte fields are grouped
// before pointer-sized fields to keep the 64-bit Go representation at 72 bytes.
type RequestInfo struct {
	ReqID   uint32
	Opcode  RequestOpcode
	Version uint8
	Route   string
	Payload []byte
	Options []Option
}

// Clone returns an independently owned RequestInfo. Payload, Route and all
// option strings share one byte arena, avoiding one allocation per string.
func (r *RequestInfo) Clone() *RequestInfo {
	if r == nil {
		return nil
	}

	total := len(r.Payload) + len(r.Route)
	for i := range r.Options {
		total += len(r.Options[i].Key) + len(r.Options[i].Value)
	}

	var arena []byte
	if total != 0 {
		arena = make([]byte, total)
	}
	cursor := 0

	cloneString := func(value string) string {
		if len(value) == 0 {
			return ""
		}
		end := cursor + len(value)
		field := arena[cursor:end]
		copy(field, value)
		cursor = end
		return unsafe.String(unsafe.SliceData(field), len(field))
	}

	var payload []byte
	if len(r.Payload) != 0 {
		end := cursor + len(r.Payload)
		payload = arena[cursor:end:end]
		copy(payload, r.Payload)
		cursor = end
	}

	clone := &RequestInfo{
		ReqID:   r.ReqID,
		Opcode:  r.Opcode,
		Version: r.Version,
		Route:   cloneString(r.Route),
		Payload: payload,
	}
	if len(r.Options) != 0 {
		clone.Options = make([]Option, len(r.Options))
		for i := range r.Options {
			clone.Options[i] = Option{
				Key:   cloneString(r.Options[i].Key),
				Value: cloneString(r.Options[i].Value),
			}
		}
	}
	return clone
}

type Response struct {
	Options []Option
	Payload []byte
	Route   string
	ReqID   uint32
	Version uint8 // The native server currently sets the protocol version itself.
	Opcode  ResponseOpcode
}

type BigBytesConfig struct {
	OptionsLenOrder uint8
	PayloadLenOrder uint8
	ReqIDOrder      uint8
}

type LoggingConfig struct {
	queueCapacity uint16
	enabled       bool
	level         LogLevel
	showTarget    bool
	ansi          bool
	lossy         bool
}

type FramerConfig struct {
	MaxMessageLength uint32
	OpcodePos        uint8
	VersionPos       uint8
	RouteLenPos      uint8
	RouteOrder       uint8
	PayloadOrder     uint8
	OptionsOrder     uint8
	OptionsCountPos  uint8
	OptionsKeyFirst  bool
	HeaderLength     uint8
	BigBytesConfig   BigBytesConfig
}

// ServerConfig is a Go-side configuration object, not a C ABI mirror. Its
// field order groups pointer-sized, 64-bit and 32-bit values to minimize
// alignment gaps while retaining keyed-literal source compatibility.
type ServerConfig struct {
	BindIP         string
	DrainTimeout   time.Duration
	ShutdownGrace  time.Duration
	RequestTimeout time.Duration
	WriteTimeout   time.Duration
	SocketBackoff  time.Duration
	Framer         FramerConfig
	MaxBatch       uint32
	MaxInFlight    uint32
	MaxConnections uint32
	loggingConfig  LoggingConfig
	Port           uint16
}

// TLSConfig enables TLS without changing ServerConfig or the native ABI.
type TLSConfig struct {
	CertificatePath  string
	KeyPath          string
	HandshakeTimeout time.Duration
}

// RouteHandler runs synchronously on a Tokio worker. It must be short and
// non-blocking. RequestInfo is borrowed and valid only until the handler
// returns. Use request.Clone() before retaining data or handing it to a goroutine.
type RouteHandler func(request *RequestInfo, response *ResponseBuilder) error

// ChannelHandler runs synchronously on a Tokio worker. RequestInfo is borrowed
// and callback-scoped. Use request.Clone() before retaining it or deferring work.
type ChannelHandler func(request *RequestInfo, connectionID uint32) error

package cabi

import (
	"fmt"
	"log"
	"runtime"
	"strings"
	"unsafe"
)

const (
	responseFlagActive uint8 = 1 << iota
	responseFlagHasRequestPayload
	responseFlagUseRequestPayload
)

// ResponseBuilder is callback-scoped response state. It commits the complete
// response in one unified Native ABI call. Its field order groups pointer-sized
// fields and fixed buffers to avoid avoidable alignment gaps.
type ResponseBuilder struct {
	payload                 []byte
	payloadString           string
	route          					string
	nativeOverflow          []nativeOptionInfo
	nativeRequestPayload    unsafe.Pointer
	nativeRequestPayloadLen uint32

	inlinePayload [128]byte
	nativeInline  [8]nativeOptionInfo
	nativeInfo    nativeResponseInfo

	optionCount uint8
	opcode      ResponseOpcode
	flags       uint8
}

func (b *ResponseBuilder) active() bool {
	return b != nil && b.flags&responseFlagActive != 0
}

func (b *ResponseBuilder) setFlag(flag uint8, enabled bool) {
	if enabled {
		b.flags |= flag
	} else {
		b.flags &^= flag
	}
}

func newResponseBuilder() ResponseBuilder {
	var builder ResponseBuilder
	builder.resetForReuse()
	return builder
}

// resetForReuse clears all references but retains overflow capacities.
func (b *ResponseBuilder) resetForReuse() {
	count := int(b.optionCount)
	if count <= len(b.nativeInline) {
		clear(b.nativeInline[:count])
	} else {
		clear(b.nativeOverflow[:count])
	}

	b.payload = nil
	b.payloadString = ""
	b.nativeOverflow = b.nativeOverflow[:0]
	b.nativeRequestPayload = nil
	b.nativeRequestPayloadLen = 0
	b.nativeInfo = nativeResponseInfo{}
	b.optionCount = 0
	b.opcode = StatusOK
	b.flags = responseFlagActive
}

func (b *ResponseBuilder) setNativeRequestRoute(
    pointer unsafe.Pointer,
    length uint8,
) {
    if length == 0 {
        b.route = ""
        return
    }

    b.route = unsafe.String((*byte)(pointer), int(length))
}

// SetStatus changes the response opcode. The native server controls protocol version.
func (b *ResponseBuilder) SetStatus(opcode ResponseOpcode) error {
	if !b.active() || !validResponseOpcode(opcode) {
		return ErrInvalidArgument
	}
	b.opcode = opcode
	return nil
}


// SetRoute changes the response route.
func (b *ResponseBuilder) SetRoute(route string) error {
	if !b.active() {
		return ErrInvalidArgument
	}
	if len(route) > 255 {
		return ErrInvalidArgument
	}
	b.route = route
	return nil
}


// SetPayload forwards the original borrowed request slice unchanged when
// possible. Other payloads up to 128 bytes are copied into inline storage;
// larger payloads are copied by Rust during the completion call.
func (b *ResponseBuilder) SetPayload(payload []byte) error {
	if !b.active() {
		return ErrInvalidArgument
	}
	b.payloadString = ""
	b.setFlag(responseFlagUseRequestPayload, false)
	if len(payload) != 0 && b.flags&responseFlagHasRequestPayload != 0 &&
		uint32(len(payload)) == b.nativeRequestPayloadLen &&
		byteSlicePointer(payload) == b.nativeRequestPayload {
		b.payload = payload
		return nil
	}
	if len(payload) <= len(b.inlinePayload) {
		copy(b.inlinePayload[:], payload)
		b.payload = b.inlinePayload[:len(payload)]
		return nil
	}
	b.payload = payload
	return nil
}

// SetPayloadInline copies a short response into the fixed 128-byte builder
// buffer. The caller may pass stack-backed data without causing it to escape.
func (b *ResponseBuilder) SetPayloadInline(payload []byte) error {
	if !b.active() || len(payload) > len(b.inlinePayload) {
		return ErrInvalidArgument
	}
	b.payloadString = ""
	b.setFlag(responseFlagUseRequestPayload, false)
	copy(b.inlinePayload[:], payload)
	b.payload = b.inlinePayload[:len(payload)]
	return nil
}

// SetPayloadString avoids a string-to-byte-slice copy. Rust consumes the data
// synchronously during the completion call; the builder keeps the string alive.
func (b *ResponseBuilder) SetPayloadString(payload string) error {
	if !b.active() {
		return ErrInvalidArgument
	}
	b.setFlag(responseFlagUseRequestPayload, false)
	b.payloadString = payload
	if len(payload) == 0 {
		b.payload = nil
	} else {
		b.payload = unsafe.Slice(unsafe.StringData(payload), len(payload))
	}
	return nil
}

func (b *ResponseBuilder) setNativeRequestPayload(pointer unsafe.Pointer, length uint32) {
	b.nativeRequestPayload = pointer
	b.nativeRequestPayloadLen = length
	b.setFlag(responseFlagHasRequestPayload, length == 0 || pointer != nil)
}

// AddOption stores native descriptors directly. Their pointer fields keep the
// immutable Go string data alive until the synchronous completion call. This
// avoids maintaining a second Option array and avoids rebuilding descriptors.
// Eight descriptors are inline; larger lists reuse an overflow slice.
func (b *ResponseBuilder) AddOption(key, value string) error {
	if !b.active() {
		return ErrInvalidArgument
	}
	if key == "" || value == "" || strings.IndexByte(key, 0) >= 0 || strings.IndexByte(value, 0) >= 0 {
		return fmt.Errorf("%w: option key and value must be non-empty and cannot contain NUL", ErrInvalidArgument)
	}
	count := int(b.optionCount)
	if len(key) > 65535 || len(value) > 65535 || count >= 255 {
		return fmt.Errorf("%w: option size/count exceeds protocol limits", ErrInvalidArgument)
	}

	info := nativeOptionInfo{
		keyPointer:   stringDataPointer(key),
		keyLength:    uint16(len(key)),
		valuePointer: stringDataPointer(value),
		valueLength:  uint16(len(value)),
	}
	if count < len(b.nativeInline) {
		b.nativeInline[count] = info
	} else {
		if count == len(b.nativeInline) {
			// The native ABI expects one contiguous option array. Move the first
			// eight descriptors into reusable overflow storage only when needed.
			b.nativeOverflow = append(b.nativeOverflow[:0], b.nativeInline[:]...)
			clear(b.nativeInline[:])
		}
		b.nativeOverflow = append(b.nativeOverflow, info)
	}
	b.optionCount++
	return nil
}

func (b *ResponseBuilder) optionDescriptors() []nativeOptionInfo {
	if b == nil || b.optionCount == 0 {
		return nil
	}
	count := int(b.optionCount)
	if count <= len(b.nativeInline) {
		return b.nativeInline[:count]
	}
	return b.nativeOverflow[:count]
}

func validResponseOpcode(opcode ResponseOpcode) bool {
	return opcode >= StatusOK && opcode <= StatusTimeout
}

// makeNativeResponseInfo builds the C ABI descriptor without copying payload
// or option strings. All input memory must stay alive through the native call.
func makeNativeResponseInfo(
	opcode ResponseOpcode,
	payload []byte,
	options []Option,
	inline *[8]nativeOptionInfo,
	overflow *[]nativeOptionInfo,
) (nativeResponseInfo, []nativeOptionInfo, error) {
	if opcode == 0 {
		opcode = StatusMessage
	}
	if !validResponseOpcode(opcode) || len(options) > 255 || inline == nil {
		return nativeResponseInfo{}, nil, ErrInvalidArgument
	}

	var views []nativeOptionInfo
	if len(options) <= len(inline) {
		views = inline[:len(options)]
	} else {
		if overflow == nil {
			return nativeResponseInfo{}, nil, ErrInvalidArgument
		}
		if cap(*overflow) < len(options) {
			*overflow = make([]nativeOptionInfo, len(options))
		} else {
			*overflow = (*overflow)[:len(options)]
		}
		views = *overflow
	}

	for i, option := range options {
		if option.Key == "" || option.Value == "" || len(option.Key) > 65535 || len(option.Value) > 65535 ||
			strings.IndexByte(option.Key, 0) >= 0 || strings.IndexByte(option.Value, 0) >= 0 {
			clear(views)
			return nativeResponseInfo{}, nil, ErrInvalidArgument
		}
		views[i] = nativeOptionInfo{
			keyPointer:   stringDataPointer(option.Key),
			keyLength:    uint16(len(option.Key)),
			valuePointer: stringDataPointer(option.Value),
			valueLength:  uint16(len(option.Value)),
		}
	}

	info := nativeResponseInfo{
		opcode:     uint8(opcode),
		payload:    byteSlicePointer(payload),
		payloadLen: uint32(len(payload)),
	}
	if len(views) != 0 {
		info.options = unsafe.Pointer(unsafe.SliceData(views))
		info.optionsCount = uint8(len(views))
	}
	return info, views, nil
}

// makeNativeResponseInfoFromDescriptors builds the response envelope around
// descriptors already validated and owned by ResponseBuilder.
func makeNativeResponseInfoFromDescriptors(
	opcode ResponseOpcode,
	payload []byte,
	route string,
	options []nativeOptionInfo,
) (nativeResponseInfo, error) {
	if opcode == 0 {
		opcode = StatusMessage
	}
	if !validResponseOpcode(opcode) || len(options) > 255 || len(route) > 255  {
		return nativeResponseInfo{}, ErrInvalidArgument
	}

	info := nativeResponseInfo{
		opcode:     uint8(opcode),
		payload:    byteSlicePointer(payload),
		payloadLen: uint32(len(payload)),
		route: stringDataPointer(route),
		route_len: uint8(len(route)),
	}
	if len(options) != 0 {
		info.options = unsafe.Pointer(unsafe.SliceData(options))
		info.optionsCount = uint8(len(options))
	}
	return info, nil
}

func completeRoute(api *nativeAPI, completionToken unsafe.Pointer, builder *ResponseBuilder) {
	if !builder.active() || api == nil || api.requestComplete == nil || completionToken == nil {
		return
	}

	views := builder.optionDescriptors()
	info, err := makeNativeResponseInfoFromDescriptors(builder.opcode, builder.payload, builder.route, views)
	if err != nil {
		logNativeResponseError(err)
		builder.opcode = StatusInternalError
		builder.payloadString = ""
		builder.setFlag(responseFlagUseRequestPayload, false)
		count := int(builder.optionCount)
		if count <= len(builder.nativeInline) {
			clear(builder.nativeInline[:count])
		} else {
			clear(builder.nativeOverflow[:count])
		}
		builder.optionCount = 0
		builder.nativeOverflow = builder.nativeOverflow[:0]
		const fallback = "Internal server error"
		builder.payload = builder.inlinePayload[:len(fallback)]
		copy(builder.payload, fallback)
		info, err = makeNativeResponseInfoFromDescriptors(builder.opcode, builder.payload, builder.route, nil)
		if err != nil {
			builder.setFlag(responseFlagActive, false)
			return
		}
	}
	if builder.flags&responseFlagUseRequestPayload != 0 {
		info.payload = builder.nativeRequestPayload
		info.payloadLen = builder.nativeRequestPayloadLen
	}
	builder.nativeInfo = info
	status := api.requestComplete(completionToken, unsafe.Pointer(&builder.nativeInfo))

	runtime.KeepAlive(builder.payload)
	runtime.KeepAlive(builder.payloadString)
	runtime.KeepAlive(builder.inlinePayload)
	runtime.KeepAlive(builder.nativeInline)
	runtime.KeepAlive(builder.nativeOverflow)
	runtime.KeepAlive(views)
	runtime.KeepAlive(&builder.nativeInfo)
	runtime.KeepAlive(builder)

	builder.setFlag(responseFlagActive, false)
	if status != MMAOK {
		logNativeResponseError(statusError(status))
	}
}

func logNativeResponseError(err error) {
	if err != nil {
		log.Printf("MMA response completion failed: %v", err)
	}
}

package cabi

import (
	"testing"
	"unsafe"
)

// These checks describe the 64-bit ABI used by the published native binaries.
// Keep native_types.go synchronized with #[repr(C)] structures in src/c_api.rs
// and the public declarations in include/mma.h.
func TestNativeABILayouts64Bit(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("native release artifacts currently target 64-bit platforms")
	}

	tests := []struct {
		name string
		got  uintptr
		want uintptr
	}{
		{"MMA_BigBytesConfig", unsafe.Sizeof(nativeBigBytesConfig{}), 3},
		{"MMA_FramerConfig", unsafe.Sizeof(nativeFramerConfig{}), 16},
		{"MMA_TLSConfig", unsafe.Sizeof(nativeTLSConfig{}), 24},
		{"MMA_ServerConfig", unsafe.Sizeof(nativeServerConfig{}), 88},
		{"MMA_OptionInfo", unsafe.Sizeof(nativeOptionInfo{}), 24},
		{"MMA_RequestInfo", unsafe.Sizeof(nativeRequestInfo{}), 40},
		{"MMA_ResponseInfo", unsafe.Sizeof(nativeResponseInfo{}), 32},
	}

	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			if test.got != test.want {
				t.Errorf("sizeof(%s) = %d, want %d", test.name, test.got, test.want)
			}
		})
	}
}

func TestNativeABIAlignments64Bit(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("native release artifacts currently target 64-bit platforms")
	}

	tests := []struct {
		name string
		got  uintptr
		want uintptr
	}{
		{"MMA_BigBytesConfig", unsafe.Alignof(nativeBigBytesConfig{}), 1},
		{"MMA_FramerConfig", unsafe.Alignof(nativeFramerConfig{}), 4},
		{"MMA_TLSConfig", unsafe.Alignof(nativeTLSConfig{}), 8},
		{"MMA_ServerConfig", unsafe.Alignof(nativeServerConfig{}), 8},
		{"MMA_OptionInfo", unsafe.Alignof(nativeOptionInfo{}), 8},
		{"MMA_RequestInfo", unsafe.Alignof(nativeRequestInfo{}), 8},
		{"MMA_ResponseInfo", unsafe.Alignof(nativeResponseInfo{}), 8},
	}

	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			if test.got != test.want {
				t.Errorf("alignof(%s) = %d, want %d", test.name, test.got, test.want)
			}
		})
	}
}

func TestNativeABILayoutOffsets64Bit(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("native release artifacts currently target 64-bit platforms")
	}

	checks := []struct {
		name string
		got  uintptr
		want uintptr
	}{
		// MMA_FramerConfig
		{"MMA_FramerConfig.max_message_length", unsafe.Offsetof(nativeFramerConfig{}.maxMessageLength), 0},
		{"MMA_FramerConfig.opcode_pos", unsafe.Offsetof(nativeFramerConfig{}.opcodePos), 4},
		{"MMA_FramerConfig.big_bytes_config", unsafe.Offsetof(nativeFramerConfig{}.bigBytesConfig), 13},

		// MMA_TLSConfig
		{"MMA_TLSConfig.certificate_path", unsafe.Offsetof(nativeTLSConfig{}.certificatePath), 0},
		{"MMA_TLSConfig.key_path", unsafe.Offsetof(nativeTLSConfig{}.keyPath), 8},
		{"MMA_TLSConfig.handshake_timeout", unsafe.Offsetof(nativeTLSConfig{}.handshakeTimeoutMS), 16},

		// MMA_ServerConfig: compact field order; no synthetic reserved field.
		{"MMA_ServerConfig.bind_ip", unsafe.Offsetof(nativeServerConfig{}.bindIP), 0},
		{"MMA_ServerConfig.tls_config", unsafe.Offsetof(nativeServerConfig{}.tlsConfig), 8},
		{"MMA_ServerConfig.drain_timeout_ms", unsafe.Offsetof(nativeServerConfig{}.drainTimeoutMS), 16},
		{"MMA_ServerConfig.shutdown_grace_ms", unsafe.Offsetof(nativeServerConfig{}.shutdownGraceMS), 24},
		{"MMA_ServerConfig.request_timeout_ms", unsafe.Offsetof(nativeServerConfig{}.requestTimeoutMS), 32},
		{"MMA_ServerConfig.write_timeout_ms", unsafe.Offsetof(nativeServerConfig{}.writeTimeoutMS), 40},
		{"MMA_ServerConfig.socket_backoff_us", unsafe.Offsetof(nativeServerConfig{}.socketBackoffUS), 48},
		{"MMA_ServerConfig.framer", unsafe.Offsetof(nativeServerConfig{}.framer), 56},
		{"MMA_ServerConfig.max_batch", unsafe.Offsetof(nativeServerConfig{}.maxBatch), 72},
		{"MMA_ServerConfig.max_in_flight", unsafe.Offsetof(nativeServerConfig{}.maxInFlight), 76},
		{"MMA_ServerConfig.max_connections", unsafe.Offsetof(nativeServerConfig{}.maxConnections), 80},
		{"MMA_ServerConfig.port", unsafe.Offsetof(nativeServerConfig{}.port), 84},

		// MMA_OptionInfo
		{"MMA_OptionInfo.key", unsafe.Offsetof(nativeOptionInfo{}.keyPointer), 0},
		{"MMA_OptionInfo.value", unsafe.Offsetof(nativeOptionInfo{}.valuePointer), 8},
		{"MMA_OptionInfo.key_len", unsafe.Offsetof(nativeOptionInfo{}.keyLength), 16},
		{"MMA_OptionInfo.value_len", unsafe.Offsetof(nativeOptionInfo{}.valueLength), 18},

		// MMA_RequestInfo
		{"MMA_RequestInfo.route", unsafe.Offsetof(nativeRequestInfo{}.route), 0},
		{"MMA_RequestInfo.payload", unsafe.Offsetof(nativeRequestInfo{}.payload), 8},
		{"MMA_RequestInfo.options", unsafe.Offsetof(nativeRequestInfo{}.options), 16},
		{"MMA_RequestInfo.payload_len", unsafe.Offsetof(nativeRequestInfo{}.payloadLen), 24},
		{"MMA_RequestInfo.request_id", unsafe.Offsetof(nativeRequestInfo{}.requestID), 28},
		{"MMA_RequestInfo.route_len", unsafe.Offsetof(nativeRequestInfo{}.routeLen), 32},
		{"MMA_RequestInfo.opcode", unsafe.Offsetof(nativeRequestInfo{}.opcode), 33},
		{"MMA_RequestInfo.version", unsafe.Offsetof(nativeRequestInfo{}.version), 34},
		{"MMA_RequestInfo.options_count", unsafe.Offsetof(nativeRequestInfo{}.optionsCount), 35},

		// MMA_ResponseInfo
		{"MMA_ResponseInfo.route", unsafe.Offsetof(nativeResponseInfo{}.route), 0},
		{"MMA_ResponseInfo.payload", unsafe.Offsetof(nativeResponseInfo{}.payload), 8},
		{"MMA_ResponseInfo.options", unsafe.Offsetof(nativeResponseInfo{}.options), 16},
		{"MMA_ResponseInfo.payload_len", unsafe.Offsetof(nativeResponseInfo{}.payloadLen), 24},
		{"MMA_ResponseInfo.opcode", unsafe.Offsetof(nativeResponseInfo{}.opcode), 28},
		{"MMA_ResponseInfo.route_len", unsafe.Offsetof(nativeResponseInfo{}.route_len), 29},
		{"MMA_ResponseInfo.options_count", unsafe.Offsetof(nativeResponseInfo{}.optionsCount), 30},
	}

	for _, check := range checks {
		t.Run(check.name, func(t *testing.T) {
			if check.got != check.want {
				t.Errorf("offset(%s) = %d, want %d", check.name, check.got, check.want)
			}
		})
	}
}

func TestGoHotPathStructLayouts64Bit(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("size expectations are for 64-bit builds")
	}

	tests := []struct {
		name string
		got  uintptr
		want uintptr
	}{
		{"RequestInfo", unsafe.Sizeof(RequestInfo{}), 72},
		{"Option", unsafe.Sizeof(Option{}), 32},
		{"TLSConfig", unsafe.Sizeof(TLSConfig{}), 40},
		{"callbackEntry", unsafe.Sizeof(callbackEntry{}), 32},
		{"ServerConfig", unsafe.Sizeof(ServerConfig{}), 88},
		{"Response", unsafe.Sizeof(Response{}), 56},
		{"ResponseBuilder", unsafe.Sizeof(ResponseBuilder{}), 440},
		{"requestStorage", unsafe.Sizeof(requestStorage{}), 800},
		{"channelSendScratch", unsafe.Sizeof(channelSendScratch{}), 256},
		{"Server", unsafe.Sizeof(Server{}), 72},
		{"ServerHandle", unsafe.Sizeof(ServerHandle{}), 24},
	}

	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			if test.got != test.want {
				t.Errorf("sizeof(%s) = %d, want %d", test.name, test.got, test.want)
			}
		})
	}
}

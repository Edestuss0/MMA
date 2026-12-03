package cabi

import (
	"testing"
	"unsafe"
)

// The published native binaries currently target 64-bit Windows, Linux and
// macOS. These tests keep Go's mirrors synchronized with include/mma.h.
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
		{"MMA_OptionInfo", unsafe.Sizeof(nativeOptionInfo{}), 32},
		{"MMA_RequestInfo", unsafe.Sizeof(nativeRequestInfo{}), 56},
		{"MMA_ResponseInfo", unsafe.Sizeof(nativeResponseInfo{}), 40},
		{"MMA_ServerConfig", unsafe.Sizeof(nativeServerConfig{}), 88},
	}
	for _, test := range tests {
		if test.got != test.want {
			t.Errorf("sizeof(%s) = %d, want %d", test.name, test.got, test.want)
		}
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
		{"MMA_ServerConfig.tls_config", unsafe.Offsetof(nativeServerConfig{}.tlsConfig), 80},
		{"MMA_RequestInfo.request_id", unsafe.Offsetof(nativeRequestInfo{}.requestID), 20},
		{"MMA_RequestInfo.payload", unsafe.Offsetof(nativeRequestInfo{}.payload), 24},
		{"MMA_RequestInfo.payload_len", unsafe.Offsetof(nativeRequestInfo{}.payloadLen), 32},
		{"MMA_RequestInfo.options", unsafe.Offsetof(nativeRequestInfo{}.options), 40},
		{"MMA_RequestInfo.options_count", unsafe.Offsetof(nativeRequestInfo{}.optionsCount), 48},
		{"MMA_ResponseInfo.options", unsafe.Offsetof(nativeResponseInfo{}.options), 24},
	}
	for _, check := range checks {
		if check.got != check.want {
			t.Errorf("offset(%s) = %d, want %d", check.name, check.got, check.want)
		}
	}
}

func TestGoHotPathStructLayouts64Bit(t *testing.T) {
	if unsafe.Sizeof(uintptr(0)) != 8 {
		t.Skip("size expectations are for 64-bit builds")
	}
	if got := unsafe.Sizeof(RequestInfo{}); got != 72 {
		t.Errorf("sizeof(RequestInfo) = %d, want 72", got)
	}
	if got := unsafe.Sizeof(Option{}); got != 32 {
		t.Errorf("sizeof(Option) = %d, want 32", got)
	}
	if got := unsafe.Sizeof(TLSConfig{}); got != 40 {
		t.Errorf("sizeof(TLSConfig) = %d, want 40", got)
	}
	if got := unsafe.Sizeof(callbackEntry{}); got != 32 {
		t.Errorf("sizeof(callbackEntry) = %d, want 32", got)
	}
	if got := unsafe.Sizeof(ServerConfig{}); got != 88 {
		t.Errorf("sizeof(ServerConfig) = %d, want 88", got)
	}
	if got := unsafe.Sizeof(Response{}); got != 56 {
		t.Errorf("sizeof(Response) = %d, want 56", got)
	}
	if got := unsafe.Sizeof(ResponseBuilder{}); got != 512 {
		t.Errorf("sizeof(ResponseBuilder) = %d, want 512", got)
	}
	if got := unsafe.Sizeof(requestStorage{}); got != 872 {
		t.Errorf("sizeof(requestStorage) = %d, want 872", got)
	}
	if got := unsafe.Sizeof(channelSendScratch{}); got != 328 {
		t.Errorf("sizeof(channelSendScratch) = %d, want 328", got)
	}
	if got := unsafe.Sizeof(Server{}); got != 72 {
		t.Errorf("sizeof(Server) = %d, want 72", got)
	}
	if got := unsafe.Sizeof(ServerHandle{}); got != 24 {
		t.Errorf("sizeof(ServerHandle) = %d, want 24", got)
	}
}

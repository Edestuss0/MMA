package cabi

import (
	"fmt"
	"path/filepath"
	"runtime"
	"sync"
	"unsafe"

	"github.com/ebitengine/purego"
)

const requiredNativeABIVersion uint32 = 4

type nativeAPI struct {
	library uintptr

	abiVersion               func() uint32
	serverConfigDefault      func(unsafe.Pointer) int32
	serverCreate             func(unsafe.Pointer, unsafe.Pointer) int32
	serverRegisterRoute      func(unsafe.Pointer, unsafe.Pointer, uintptr, uintptr, uintptr) int32
	serverRegisterChannel    func(unsafe.Pointer, unsafe.Pointer, uintptr, uintptr, uintptr) int32
	serverRegisterConnect    func(unsafe.Pointer, uintptr, uintptr) int32
	serverRegisterDisconnect func(unsafe.Pointer, uintptr, uintptr) int32
	serverStart              func(unsafe.Pointer) int32
	serverLocalPort          func(unsafe.Pointer, unsafe.Pointer) int32
	serverStop               func(unsafe.Pointer) int32
	serverDestroyChecked     func(unsafe.Pointer) int32

	serverGetHandle           func(unsafe.Pointer, unsafe.Pointer) int32
	serverHandleDestroy       func(unsafe.Pointer)
	serverHandleSendToChannel func(unsafe.Pointer, uint32, uint32, unsafe.Pointer) int32
	serverHandleChangeConfig  func(unsafe.Pointer, unsafe.Pointer) int32

	requestComplete func(unsafe.Pointer, unsafe.Pointer) int32

	routeCallback   uintptr
	channelCallback uintptr
}

var (
	apiMu     sync.Mutex
	loadedAPI *nativeAPI
)

func getNativeAPI() (*nativeAPI, error) {
	apiMu.Lock()
	defer apiMu.Unlock()

	if loadedAPI != nil {
		return loadedAPI, nil
	}

	libraryPath, err := locateNativeLibrary()
	if err != nil {
		return nil, err
	}
	if runtime.GOOS == "windows" {
		addDLLSearchPath(filepath.Dir(libraryPath))
	}

	library, err := openNativeLibrary(libraryPath)
	if err != nil {
		return nil, fmt.Errorf("load MMA native library %q: %w", libraryPath, err)
	}

	api := &nativeAPI{library: library}
	if err := bindNativeFunction(library, "mma_abi_version", &api.abiVersion); err != nil {
		_ = closeNativeLibrary(library)
		return nil, fmt.Errorf("native library does not expose the MMA ABI version; rebuild the Rust library for ABI 4: %w", err)
	}
	version := api.abiVersion()
	if version != requiredNativeABIVersion {
		_ = closeNativeLibrary(library)
		return nil, fmt.Errorf("MMA ABI mismatch: Go binding requires ABI %d, native library reports ABI %d; rebuild the Rust library from the matching source", requiredNativeABIVersion, version)
	}

	bindings := []struct {
		name string
		fn   any
	}{
		{"mma_server_config_default", &api.serverConfigDefault},
		{"mma_server_create", &api.serverCreate},
		{"mma_server_register_route", &api.serverRegisterRoute},
		{"mma_server_register_channel_handler", &api.serverRegisterChannel},
		{"mma_server_register_on_channel_connect_handler", &api.serverRegisterConnect},
		{"mma_server_register_on_channel_disconnect_handler", &api.serverRegisterDisconnect},
		{"mma_server_start", &api.serverStart},
		{"mma_server_local_port", &api.serverLocalPort},
		{"mma_server_stop", &api.serverStop},
		{"mma_server_destroy_checked", &api.serverDestroyChecked},
		{"mma_server_get_handle", &api.serverGetHandle},
		{"mma_server_handle_destroy", &api.serverHandleDestroy},
		{"mma_server_handle_send_to_channel", &api.serverHandleSendToChannel},
		{"mma_server_handle_change_config", &api.serverHandleChangeConfig},
		{"mma_request_complete", &api.requestComplete},
	}

	for _, binding := range bindings {
		if err := bindNativeFunction(library, binding.name, binding.fn); err != nil {
			_ = closeNativeLibrary(library)
			return nil, err
		}
	}

	var callbackErr error
	api.routeCallback, callbackErr = createNativeCallback(nativeRouteCallback)
	if callbackErr != nil {
		_ = closeNativeLibrary(library)
		return nil, fmt.Errorf("create MMA route callback: %w", callbackErr)
	}
	api.channelCallback, callbackErr = createNativeCallback(nativeChannelCallback)
	if callbackErr != nil {
		_ = closeNativeLibrary(library)
		return nil, fmt.Errorf("create MMA channel callback: %w", callbackErr)
	}

	// The callback trampolines and the native library remain loaded for the
	// lifetime of the process. purego callback trampolines are not reclaimable.
	loadedAPI = api
	return api, nil
}

func bindNativeFunction(library uintptr, name string, fn any) (err error) {
	address, err := lookupNativeSymbol(library, name)
	if err != nil {
		return fmt.Errorf("resolve MMA symbol %q: %w", name, err)
	}
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("bind MMA symbol %q: %v", name, recovered)
		}
	}()
	purego.RegisterFunc(fn, address)
	return nil
}

func createNativeCallback(fn any) (callback uintptr, err error) {
	defer func() {
		if recovered := recover(); recovered != nil {
			err = fmt.Errorf("purego callback ABI is unsupported on %s/%s: %v", runtime.GOOS, runtime.GOARCH, recovered)
		}
	}()
	return purego.NewCallback(fn), nil
}

//go:build native_integration

package cabi

import (
	"net"
	"testing"
	"time"
)

func TestDefaultServerConfigMirrorsNativeDefaults(t *testing.T) {
	config, err := DefaultServerConfig()
	if err != nil {
		t.Fatal(err)
	}

	if config.BindIP != "0.0.0.0" || config.Port != 8080 {
		t.Fatalf("unexpected bind defaults: %s:%d", config.BindIP, config.Port)
	}

	if config.MaxBatch != 16 ||
		config.MaxInFlight != 1024 ||
		config.MaxConnections != 128000 {
		t.Fatalf("unexpected concurrency defaults: %+v", config)
	}

	if config.DrainTimeout != 2*time.Second ||
		config.ShutdownGrace != 10*time.Second ||
		config.RequestTimeout != 10*time.Second ||
		config.WriteTimeout != 10*time.Second ||
		config.SocketBackoff != time.Millisecond {
		t.Fatalf("unexpected timeout defaults: %+v", config)
	}

	wantFramer := FramerConfig{
		MaxMessageLength: 10_000_000,
		OpcodePos:        1,
		VersionPos:       2,
		RouteLenPos:      3,
		RouteOrder:       1,
		PayloadOrder:     3,
		OptionsOrder:     2,
		OptionsCountPos:  4,
		OptionsKeyFirst:  true,
		HeaderLength:     17,
		BigBytesConfig: BigBytesConfig{
			OptionsLenOrder: 1,
			PayloadLenOrder: 2,
			ReqIDOrder:      3,
		},
	}

	if config.Framer != wantFramer {
		t.Fatalf(
			"unexpected framer defaults:\n got: %+v\nwant: %+v",
			config.Framer,
			wantFramer,
		)
	}
}

func TestCreateServerAndRegisterCallbacks(t *testing.T) {
	config, err := DefaultServerConfig()
	if err != nil {
		t.Fatal(err)
	}

	server, err := NewServer(config)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}

	defer func() {
		if err := server.Close(); err != nil {
			t.Errorf("Server.Close: %v", err)
		}
	}()

	if err := server.RegisterRoute(
		"go_echo",
		func(request *RequestInfo, response *ResponseBuilder) error {
			if err := response.SetStatus(StatusOK); err != nil {
				return err
			}
			return response.SetPayload(request.Payload)
		},
	); err != nil {
		t.Fatalf("RegisterRoute: %v", err)
	}

	if err := server.RegisterChannelHandler(
		"go_chat",
		func(*RequestInfo, uint32) error {
			return nil
		},
	); err != nil {
		t.Fatalf("RegisterChannelHandler: %v", err)
	}

	if err := server.RegisterOnChannelConnectHandler(
		func(*RequestInfo, uint32) error {
			return nil
		},
	); err != nil {
		t.Fatalf("RegisterOnChannelConnectHandler: %v", err)
	}

	if err := server.RegisterOnChannelDisconnectHandler(
		func(*RequestInfo, uint32) error {
			return nil
		},
	); err != nil {
		t.Fatalf("RegisterOnChannelDisconnectHandler: %v", err)
	}
}

// getFreeTCPPort obtains a currently unused TCP port.
// The listener is closed before MMA binds to the port.
func getFreeTCPPort(t *testing.T) uint16 {
	t.Helper()

	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("net.Listen: %v", err)
	}

	addr, ok := listener.Addr().(*net.TCPAddr)
	if !ok {
		_ = listener.Close()
		t.Fatal("listener returned an unexpected address type")
	}

	port := uint16(addr.Port)

	if err := listener.Close(); err != nil {
		t.Fatalf("listener.Close: %v", err)
	}

	return port
}

func TestStopBeforeStartDoesNotPreventStart(t *testing.T) {
	config, err := DefaultServerConfig()
	if err != nil {
		t.Fatal(err)
	}

	config.BindIP = "127.0.0.1"
	config.Port = getFreeTCPPort(t)

	server, err := NewServer(config)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}

	defer func() {
		if err := server.Close(); err != nil {
			t.Errorf("Server.Close: %v", err)
		}
	}()

	// Native mma_server_stop before Start must not prevent a later Start.
	if err := statusError(server.api.serverStop(server.ptr)); err != nil {
		t.Fatalf("native mma_server_stop before Start: %v", err)
	}

	if err := server.Start(); err != nil {
		t.Fatalf("Start after Stop-before-Start: %v", err)
	}

	got, err := server.BoundPort()
	if err != nil {
		t.Fatalf("BoundPort: %v", err)
	}

	if got == 0 {
		t.Fatal("BoundPort() returned zero, want an assigned TCP port")
	}

	if got != config.Port {
		t.Fatalf("BoundPort() = %d, want %d", got, config.Port)
	}
}

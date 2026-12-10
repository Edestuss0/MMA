# MMA Go API

**Go bindings для серверной библиотеки MMA.**

[English](README.md) · [Русский](README.ru.md) · [Документация основного проекта](../README.ru.md)

Пакет `cabi` предоставляет доступ к серверу Rust MMA через native C ABI. Он включает создание сервера, регистрацию route- и channel-callbacks, настройку TLS, отправку сообщений клиентам со стороны сервера и изменение поддерживаемых параметров конфигурации во время работы.

Для загрузки и вызова native library используется [`purego`](https://github.com/ebitengine/purego). CGO не требуется. Native library и Go-пакет должны использовать одну версию C ABI; текущая версия пакета требует **ABI 4**.

Это руководство описывает Go API серверной библиотеки. Оно не является спецификацией клиентского поведения.

## Содержание

- [Требования](#требования)
- [Установка Go-пакета](#установка-go-пакета)
- [Поиск native library](#поиск-native-library)
- [Быстрый старт](#быстрый-старт)
- [Обработчики](#обработчики)
- [RequestInfo и владение памятью](#requestinfo-и-владение-памятью)
- [ResponseBuilder](#responsebuilder)
- [Channel handlers и lifecycle callbacks](#channel-handlers-и-lifecycle-callbacks)
- [ServerHandle](#serverhandle)
- [Конфигурация](#конфигурация)
- [TLS](#tls)
- [Жизненный цикл и остановка](#жизненный-цикл-и-остановка)
- [Ошибки](#ошибки)
- [Справочник публичного API](#справочник-публичного-api)
- [Тестирование](#тестирование)

## Требования

| Компонент | Требование |
|---|---|
| Go | Go 1.25.5 или более новая версия, совместимая с директивой `go` модуля |
| Native library | MMA C ABI 4 |
| Go/native bridge | `purego` 0.11.2; CGO не требуется |
| Автоматически загружаемые native binaries | Windows/amd64, Linux/amd64, macOS/amd64, macOS/arm64 |

Go module объявлен в корне репозитория как `github.com/Edestuss0/MMA`. Bindings находятся в подкаталоге `go`, import path — `github.com/Edestuss0/MMA/go`, имя пакета — `cabi`.

## Установка Go-пакета

В снимке репозитория, описанном здесь, версия пакета — `0.3.0`, но в changelog она пока отмечена как **Unreleased**. Команду ниже используй после публикации тега `v0.3.0`:

```bash
go get github.com/Edestuss0/MMA/go@v0.3.0
```

До публикации релиза используй конкретный commit репозитория, содержащий эти Go bindings и соответствующий native library, которую собираешься загружать. Версии Go source и native library должны соответствовать ABI 4.

Импортируй пакет с явным alias:

```go
import cabi "github.com/Edestuss0/MMA/go"
```

## Поиск native library

Пакет загружает один из следующих файлов:

| Платформа | Native library |
|---|---|
| Linux | `libMMA.so` |
| macOS | `libMMA.dylib` |
| Windows | `MMA.dll` |

Загрузчик ищет библиотеку в следующем порядке:

1. `MMA_NATIVE_DIR`, если переменная задана. В каталоге должен находиться файл native library для текущей платформы. Если переменная задана, но файла нет, загрузка завершится ошибкой, а не перейдёт к скачиванию.
2. Версионированный пользовательский cache, если в нём есть подходящая native library.
3. Соответствующий native release asset на GitHub. Загрузчик скачивает архив и файл `.sha256`, проверяет SHA-256 и помещает библиотеку в cache.

Переменные окружения:

| Переменная | Поведение |
|---|---|
| `MMA_NATIVE_DIR` | Каталог с локально собранной `libMMA.so`, `libMMA.dylib` или `MMA.dll` |
| `MMA_NATIVE_VERSION` | Версия/tag native release; `latest` выбирает канал последнего релиза |
| `MMA_NATIVE_REFRESH=1` | Принудительно скачивает свежий артефакт вместо использования cache |

Если `MMA_NATIVE_VERSION` не задана, загрузчик пытается получить версию Go-модуля из build information. Если подходящей версии нет (например, при локальном `replace` или development build), используется `latest`.

Cache хранится в пользовательском каталоге кэша ОС по пути `mma-network-protocol/<version>/<GOOS>-<GOARCH>/`.

### Использование локально собранной native library

Из корня репозитория:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test ./go
```

В Windows PowerShell:

```powershell
cargo build --locked --release --lib
$env:MMA_NATIVE_DIR = (Resolve-Path .\target\release).Path
go test ./go
```

Загрузчик сначала проверяет `mma_abi_version()`, и только после совпадения ABI привязывает остальные native symbols. Несовпадение версий возвращается как явная ошибка. Нельзя обходить эту проверку или смешивать native library, header и bindings разных ABI-версий.

## Быстрый старт

Пример создаёт сервер с одним route и запускает его. В качестве исходной точки используются native defaults.

```go
package main

import (
    "log"
    "os"
    "os/signal"
    "syscall"

    cabi "github.com/Edestuss0/MMA/go"
)

func main() {
    config, err := cabi.DefaultServerConfig()
    if err != nil {
        log.Fatal(err)
    }

    config.BindIP = "127.0.0.1"
    config.Port = 8080

    server, err := cabi.NewServer(config)
    if err != nil {
        log.Fatal(err)
    }
    defer func() {
        if err := server.Close(); err != nil {
            log.Printf("close server: %v", err)
        }
    }()

    if err := server.RegisterRoute("echo", func(
        request *cabi.RequestInfo,
        response *cabi.ResponseBuilder,
    ) error {
        if err := response.SetStatus(cabi.StatusOK); err != nil {
            return err
        }
        return response.SetPayload(request.Payload)
    }); err != nil {
        log.Fatal(err)
    }

    if err := server.Start(); err != nil {
        log.Fatal(err)
    }

    port, err := server.BoundPort()
    if err != nil {
        log.Fatal(err)
    }
    log.Printf("MMA server listening on %s:%d", config.BindIP, port)

    stop := make(chan os.Signal, 1)
    signal.Notify(stop, os.Interrupt, syscall.SIGTERM)
    <-stop

    if err := server.Stop(); err != nil {
        log.Printf("stop server: %v", err)
    }
}
```

`DefaultServerConfig()` запрашивает значения у native library, поэтому библиотека должна быть доступна загрузчику ещё до этого вызова. Не начинай с нулевого `cabi.ServerConfig{}`, если только не собираешься самостоятельно заполнить все обязательные параметры.

В примере `Close()` отложен через `defer`, а при остановке вызывается `Stop()`. `Stop()` ожидает завершения native runtime thread, но не уничтожает wrapper. `Close()` уничтожает native server и освобождает регистрации callbacks.

## Обработчики

Пакет предоставляет два callback-типа:

```go
type RouteHandler func(
    request *RequestInfo,
    response *ResponseBuilder,
) error

type ChannelHandler func(
    request *RequestInfo,
    connectionID uint32,
) error
```

### Обычный route

Регистрируй route до вызова `Start()`:

```go
err := server.RegisterRoute("uppercase", func(
    request *cabi.RequestInfo,
    response *cabi.ResponseBuilder,
) error {
    if err := response.SetStatus(cabi.StatusOK); err != nil {
        return err
    }

    text := string(request.Payload)
    return response.SetPayloadString(strings.ToUpper(text))
})
```

`Handle(route, handler)` — alias для `RegisterRoute`.

Route handler выполняется синхронно внутри native callback path на Tokio worker. Он должен быть коротким и неблокирующим. Не выполняй блокирующий I/O или длительные CPU-операции внутри callback. Если handler возвращает ошибку или вызывает panic, Go callback bridge преобразует сбой в ответ внутренней ошибки и записывает диагностику стандартным пакетом Go `log`.

### Правила регистрации callbacks

- Регистрируй все handlers до вызова `Start()`.
- Route должен быть непустой корректной UTF-8 строкой длиной не более 255 байт и не должен содержать NUL.
- Дубликаты среди обычных routes и channel handlers отклоняются при инициализации native router во время запуска сервера.
- Callback registry поддерживает до 65 535 активных регистраций. При исчерпании лимита возвращается `ErrCallbackRegistryFull`.

## RequestInfo и владение памятью

`RequestInfo` — единое публичное представление входящего запроса:

```go
type RequestInfo struct {
    ReqID   uint32
    Opcode  RequestOpcode
    Version uint8
    Route   string
    Payload []byte
    Options []Option
}
```

В синхронных route- и channel-callbacks `Route`, `Payload` и option strings являются borrowed views в память native request. Они действительны только до возврата callback.

Считай `Payload` доступным только для чтения. Не изменяй его, не сохраняй и не передавай в goroutine после возврата callback. То же правило действует для `Route` и `Options`.

Перед сохранением данных запроса или передачей в асинхронную работу вызывай `Clone()`:

```go
func handler(request *cabi.RequestInfo, connectionID uint32) error {
    owned := request.Clone()

    go func() {
        processOwnedRequest(owned, connectionID)
    }()
    return nil
}
```

`Clone()` возвращает независимо владеющий данными объект. Payload, route и options копируются в одну byte arena, а не в отдельную аллокацию для каждой строки. Полученный `RequestInfo` можно сохранять и изменять в приложении.

### Модель выполнения callbacks

Синхронные route/channel/lifecycle callbacks выполняются на Tokio runtime worker. Они автоматически не переносятся в Go worker pool. Блокирующий handler может занять Tokio worker и уменьшить пропускную способность сервера.

Явные асинхронные методы регистрации channel/lifecycle handlers сначала клонируют запрос, затем вызывают handler в Go goroutine. Они создают goroutine на каждый callback и не являются ограниченным worker pool. При большом потоке событий приложение должно самостоятельно добавить bounded queue или worker pool.

## ResponseBuilder

Route handler получает `*ResponseBuilder`, область действия которого ограничена текущим callback. Его нельзя сохранять после возврата handler.

| Метод | Поведение |
|---|---|
| `SetStatus(opcode)` | Устанавливает статус ответа. Значение должно быть допустимым `ResponseOpcode`. |
| `SetRoute(route)` | Заменяет route ответа; длина не должна превышать 255 байт. |
| `SetPayload(payload)` | Устанавливает byte payload. Небольшие payload (до 128 байт) используют inline storage; неизменённый payload исходного запроса можно передать дальше без дополнительного Go-копирования. |
| `SetPayloadInline(payload)` | Копирует payload размером до 128 байт во фиксированный inline buffer builder. |
| `SetPayloadString(payload)` | Устанавливает строковый payload без предварительного преобразования в новый `[]byte`. |
| `AddOption(key, value)` | Добавляет непустую option. Длина key/value ограничена 65 535 байтами; допускается не более 255 options. |

Новый builder изначально имеет `StatusOK` и route, скопированный из входящего запроса. Если нужен успешный ответ, вызывать `SetStatus` необязательно. Версию ответа задаёт native server; поле Go `Response.Version` не используется для server push.

Bridge фиксирует полный ответ одним native ABI-вызовом до возврата callback. Rust копирует данные ответа во время этого вызова, за исключением точного echo исходного request payload: в этом случае может повторно использоваться исходная Rust allocation. Не изменяй payload или options одновременно с вызовом завершения ответа.

Пример строкового ответа с option:

```go
func handler(request *cabi.RequestInfo, response *cabi.ResponseBuilder) error {
    if err := response.SetStatus(cabi.StatusOK); err != nil {
        return err
    }
    if err := response.SetPayloadString("accepted"); err != nil {
        return err
    }
    return response.AddOption("content-type", "text/plain")
}
```

## Channel handlers и lifecycle callbacks

Channel handler получает borrowed request и назначенный сервером ID соединения:

```go
if err := server.RegisterChannelHandler("chat_send", func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    // Обработай сообщение. Перед сохранением или запуском goroutine клонируй request.
    return nil
}); err != nil {
    log.Fatal(err)
}
```

Channel handler не возвращает route response. Возвращённая Go-ошибка записывается bridge в лог; она не отправляется peer как обычный ответ.

Синхронные lifecycle hooks:

```go
server.RegisterOnChannelConnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("channel connected: id=%d", connectionID)
    return nil
})

server.RegisterOnChannelDisconnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("channel disconnected: id=%d", connectionID)
    return nil
})
```

Асинхронные варианты channel/lifecycle handlers:

- `RegisterAsyncChannelHandler`
- `RegisterOnChannelConnectAsyncHandler`
- `RegisterOnChannelDisconnectAsyncHandler`

Эти wrapper-методы клонируют `RequestInfo` до возврата из native callback и вызывают handler в Go goroutine. Они не обеспечивают ограничение параллелизма и гарантированную доставку при завершении процесса.

## ServerHandle

Получай отдельный handle после успешного `Start()`:

```go
handle, err := server.GetHandle()
if err != nil {
    return err
}
defer handle.Close()
```

### SendToChannel

```go
message := cabi.Response{
    ReqID:   0,
    Opcode:  cabi.StatusMessage,
    Route:   "notification",
    Payload: []byte("server notification"),
    Options: []cabi.Option{
        {Key: "source", Value: "server"},
    },
}

if err := handle.SendToChannel(connectionID, message); err != nil {
    return err
}
```

Ненулевой `connectionID` адресует одно активное channel-соединение. `connectionID == 0` означает broadcast. Go-метод вызывает native non-blocking send path: он не ждёт освобождения заполненной channel-очереди. Неизвестные ID, заполненные очереди и частичные ошибки broadcast возвращаются как ошибки.

Native реализация использует/копирует route, payload и options во время вызова. Не изменяй переданные slices или strings одновременно с `SendToChannel`. Конкурентные отправки поддерживаются, пока handle остаётся действительным.

`Response.Version` в этом пути игнорируется: версию ответа задаёт native server. Используются `ReqID`, `Opcode`, `Route`, `Payload` и `Options`.

### ChangeConfig

```go
next := config
next.RequestTimeout = 15 * time.Second

if err := handle.ChangeConfig(next); err != nil {
    return err
}
```

Обновление должно сохранять стартовые значения, которые нельзя менять без перезапуска. Native server отклоняет изменение bind address, connection/in-flight limits, batch size, write timeout, socket backoff, drain/shutdown timeouts и TLS settings. Go handle сохраняет TLS-настройки, с которыми был создан.

Текущая серверная реализация применяет обновления к компоненту обработки кадров и request timeout. Logging settings сейчас не отслеживаются во время работы; не используй `ChangeConfig` для динамического изменения уровня логирования.

### Владение handle

`ServerHandle` имеет независимое владение. Закрывай его только после завершения операций, использующих этот объект. Не вызывай `handle.Close()` одновременно с `SendToChannel()` или `ChangeConfig()`; горячий путь намеренно не использует mutex на каждый вызов.

## Конфигурация

Всегда начинай с native defaults:

```go
config, err := cabi.DefaultServerConfig()
if err != nil {
    return err
}

config.BindIP = "0.0.0.0"
config.Port = 8080
config.MaxConnections = 128_000
```

`DefaultServerConfig()` и `DefaultFramerConfig()` запрашивают значения у native C ABI и требуют доступной native library.

### Поля ServerConfig

| Поле | Go type | Назначение |
|---|---|---|
| `BindIP` | `string` | Локальный IP literal для bind. Должен быть непустым и не содержать NUL. Native layer не выполняет DNS resolution. |
| `Port` | `uint16` | TCP-порт. `0` запрашивает назначенный ОС порт; после `Start()` вызови `BoundPort()`. |
| `MaxBatch` | `uint32` | Размер batch ответов для native writer. |
| `MaxInFlight` | `uint32` | Общий лимит одновременно обрабатываемой работы с запросами. |
| `MaxConnections` | `uint32` | Максимальное количество принятых активных соединений. |
| `DrainTimeout` | `time.Duration` | Timeout ожидания завершения writer. |
| `ShutdownGrace` | `time.Duration` | Grace period для незавершённой работы при остановке. |
| `RequestTimeout` | `time.Duration` | Timeout обработки запроса. |
| `WriteTimeout` | `time.Duration` | Timeout response writer. |
| `SocketBackoff` | `time.Duration` | Задержка перед повторной попыткой после accept error. |
| `Framer` | `FramerConfig` | Настройки, передаваемые native framing component. Начинай с defaults и согласуй настройки приложения-клиента. |
| `LoggingConfig` | `LoggingConfig` | Начальные параметры логирования Rust. См. ограничения логирования в основном README. |

Native defaults:

| Поле | Значение |
|---|---:|
| `BindIP` / `Port` | `0.0.0.0:8080` |
| `MaxBatch` | `16` |
| `MaxInFlight` | `1_024` |
| `MaxConnections` | `128_000` |
| `DrainTimeout` | `2s` |
| `ShutdownGrace` | `10s` |
| `RequestTimeout` | `10s` |
| `WriteTimeout` | `10s` |
| `SocketBackoff` | `1ms` |
| `LoggingConfig.QueueCapacity` | `32_768` |
| `LoggingConfig.Enabled` | `true` |
| `LoggingConfig.Level` | `LogLevelWarn` |
| TLS | Выключен |

Timeout-параметры переводятся в native units: основные timeout — миллисекунды, `SocketBackoff` — микросекунды. Значения меньше одной соответствующей единицы усекаются при преобразовании. Rust validator отклоняет нулевые timeout и `SocketBackoff` больше одной секунды. Отрицательные значения отклоняются Go converter.

`ServerConfig` — Go-структура конфигурации, а не публичная копия C ABI структуры. Не используй `unsafe`, чтобы передавать её напрямую native-коду: пакет сам создаёт native descriptor.

### FramerConfig

`FramerConfig` отражает на уровне Go API настройки native server framing component. Используй `DefaultFramerConfig()` или поле `Framer`, возвращаемое `DefaultServerConfig()`, в качестве базового значения. Binding нормализует полностью нулевой `BigBytesConfig` до native defaults; произвольно недостающие поля частично заполненной структуры он не дополняет.

Это руководство намеренно не описывает внутреннее устройство framing layout. При использовании нестандартного `FramerConfig` соответствующим образом настрой клиентские приложения.

### LoggingConfig

```go
type LoggingConfig struct {
    QueueCapacity uint16
    Enabled       bool
    Level         LogLevel
    ShowTarget    bool
    Ansi          bool
    Lossy         bool
}
```

Доступны уровни `LogLevelError`, `LogLevelWarn`, `LogLevelInfo`, `LogLevelDebug` и `LogLevelTrace`. `QueueCapacity` должна быть ненулевой. В текущей native logging implementation есть ограничения по времени жизни WorkerGuard и runtime-обновлению, описанные в основном README. Не предполагай, что `ChangeConfig` применяет изменения logging settings к уже работающему процессу.

## TLS

Для создания TLS-сервера используй `NewServerWithTLS`:

```go
config, err := cabi.DefaultServerConfig()
if err != nil {
    return err
}
config.BindIP = "0.0.0.0"
config.Port = 8443

server, err := cabi.NewServerWithTLS(config, cabi.TLSConfig{
    CertificatePath:  "./certs/server.crt",
    KeyPath:          "./certs/server.key",
    HandshakeTimeout: 10 * time.Second,
})
if err != nil {
    return err
}
```

Поля `TLSConfig`:

- `CertificatePath` — путь к PEM certificate chain;
- `KeyPath` — путь к PEM private key;
- `HandshakeTimeout` — ненулевой timeout, переводимый в миллисекунды.

Файлы должны быть доступны процессу, который загружает native library. Текущая Rust TLS-конфигурация не запрашивает клиентские сертификаты. `ServerHandle.ChangeConfig()` сохраняет TLS-конфигурацию, с которой был создан handle; изменения TLS требуют перезапуска сервера.

## Жизненный цикл и остановка

Рекомендуемый порядок:

1. Вызвать `DefaultServerConfig()`.
2. Изменить необходимые поля.
3. Создать сервер через `NewServer()` или `NewServerWithTLS()`.
4. Зарегистрировать все routes, channel handlers и lifecycle hooks.
5. Один раз вызвать `Start()`.
6. Получить `BoundPort()` и при необходимости `GetHandle()`.
7. При остановке вызвать `Stop()` из goroutine, принадлежащей приложению.
8. После завершения stop вызвать `Server.Close()`, чтобы уничтожить native object и освободить регистрации callbacks.
9. Отдельно закрыть все полученные `ServerHandle` после завершения операций, которые могли их использовать.

Важные ограничения:

- Не регистрируй callbacks после `Start()`.
- Повторный вызов `Start()` возвращает `ErrServerRunning`.
- `GetHandle()` предназначен для вызова после успешного `Start()`.
- Не вызывай `Stop()` или `Close()` из route, channel или lifecycle callback. Native shutdown должен присоединиться к runtime thread и не может безопасно присоединиться к самому себе из callback context. В этом случае native layer возвращает `ErrCallbackContext`.
- `Close()` идемпотентен; всё равно вызывай его явно, а не полагайся на finalizers.
- Не допускай гонки `ServerHandle.Close()` с операциями этого handle.

## Ошибки

Основные sentinel errors:

| Ошибка | Значение |
|---|---|
| `ErrInvalidArgument` | Некорректный аргумент или входные данные |
| `ErrInvalidConfig` | Конфигурация отклонена |
| `ErrServer` | Ошибка native server operation |
| `ErrServerRunning` | Сервер уже запущен |
| `ErrClosed` | Сервер или handle закрыт |
| `ErrCallback` | Route callback завершился ошибкой |
| `ErrRequestAlreadyCompleted` | Попытка завершить запрос более одного раза |
| `ErrRequestCancelled` | Запрос отменён или превысил timeout |
| `ErrCallbackContext` | Stop/destroy вызван из native callback |
| `ErrCallbackRegistryFull` | Достигнут лимит в 65 535 активных callback registrations |
| `ErrIncomplete`, `ErrEncode`, `ErrDecode` | Ошибки codec/incomplete-data reporting |

Native status errors возвращаются как `*StatusError` с полями `Code` и `Message`. Для проверки соответствующего sentinel используй `errors.Is`:

```go
if err := server.Start(); err != nil {
    if errors.Is(err, cabi.ErrServerRunning) {
        // Обработать повторный Start.
    }
    return err
}
```

`ErrCGODisabled` устарел и сохранён для source compatibility; bindings используют `purego` и не требуют CGO.

## Справочник публичного API

### Конструкторы и defaults

```go
cabi.DefaultServerConfig() (cabi.ServerConfig, error)
cabi.DefaultFramerConfig() (cabi.FramerConfig, error)
cabi.NewServer(config cabi.ServerConfig) (*cabi.Server, error)
cabi.NewServerWithTLS(config cabi.ServerConfig, tls cabi.TLSConfig) (*cabi.Server, error)
```

### Методы Server

```go
(*cabi.Server).RegisterRoute(route string, handler cabi.RouteHandler) error
(*cabi.Server).Handle(route string, handler cabi.RouteHandler) error
(*cabi.Server).RegisterChannelHandler(route string, handler cabi.ChannelHandler) error
(*cabi.Server).RegisterAsyncChannelHandler(route string, handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelConnectHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelDisconnectHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelConnectAsyncHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelDisconnectAsyncHandler(handler cabi.ChannelHandler) error
(*cabi.Server).Start() error
(*cabi.Server).BoundPort() (uint16, error)
(*cabi.Server).GetHandle() (*cabi.ServerHandle, error)
(*cabi.Server).Stop() error
(*cabi.Server).Close() error
```

### Методы ServerHandle

```go
(*cabi.ServerHandle).SendToChannel(connectionID uint32, message cabi.Response) error
(*cabi.ServerHandle).ChangeConfig(config cabi.ServerConfig) error
(*cabi.ServerHandle).Close() error
```

### Методы Request и Response

```go
(*cabi.RequestInfo).Clone() *cabi.RequestInfo
(*cabi.ResponseBuilder).SetStatus(opcode cabi.ResponseOpcode) error
(*cabi.ResponseBuilder).SetRoute(route string) error
(*cabi.ResponseBuilder).SetPayload(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadInline(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadString(payload string) error
(*cabi.ResponseBuilder).AddOption(key, value string) error
```

## Тестирование

Из корня репозитория:

```bash
go test ./go
go vet ./go
```

Native integration tests используют реальную Rust shared library и запускаются с build tag `native_integration`:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test -tags native_integration ./go
```

Integration tests проверяют native defaults, создание сервера и регистрацию callbacks. Обычные Go unit tests не требуют native library, если конкретный тест явно не загружает её.

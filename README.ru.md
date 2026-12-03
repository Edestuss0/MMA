<div align="center">

# MMA Network Protocol

**Настраиваемый бинарный TCP-протокол: сервер на Rust, C ABI и Go bindings.**

[English](README.md) · [Русский](README.ru.md)

</div>

MMA — бинарный TCP-протокол с двумя режимами соединения: запрос/ответ (`Once`) и постоянное channel-соединение (`Channel`). Формат кадра настраивается: обе стороны должны использовать одинаковый `FramerConfig`, но позиции полей заголовка и порядок секций тела можно менять для конкретного развёртывания.

## Содержание

- [Возможности](#возможности)
- [Структура репозитория](#структура-репозитория)
- [Wire-протокол](#wire-протокол)
- [Модель соединений](#модель-соединений)
- [Конфигурация](#конфигурация)
- [Rust API](#rust-api)
- [C ABI 3](#c-abi-3)
- [Go API](#go-api)
- [Семантика доставки в каналы](#семантика-доставки-в-каналы)
- [Безопасность и эксплуатационные ограничения](#безопасность-и-эксплуатационные-ограничения)

## Возможности

- TCP-запросы/ответы и постоянные channel-соединения.
- Настраиваемые позиции полей заголовка, порядок секций тела и порядок key/value в options.
- Асинхронный Rust-сервер на Tokio.
- Необязательный server-side TLS через `tokio-rustls`.
- Глобальные ограничения количества соединений и запросов в обработке.
- Отдельные ограниченные очереди сообщений для каждого channel-соединения и server push через `ServerHandle`.
- Динамическое изменение framing-профиля и request timeout.
- C ABI 3 с единственным callback-scoped дескриптором `MMA_RequestInfo` и единым дескриптором ответа.
- Go bindings через `purego`, callback-scoped zero-copy представления запросов и переиспользуемый `ResponseBuilder`.
- Native-пакеты для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64.

MMA не определяет аутентификацию, обнаружение клиентов, гарантированную доставку сообщений или реализацию клиента. Настраиваемая раскладка не является шифрованием и не должна использоваться как граница безопасности.

## Структура репозитория

| Путь | Назначение |
|---|---|
| `src/config/` | Конфигурация сервера, TLS и framing |
| `src/core/` | Request/response типы, router, server, channel hub и handle |
| `src/network/` | Состояние соединений, обработка запросов, writer и shutdown |
| `src/protocol/framer.rs` | Кодировщик и декодировщик кадров |
| `src/c_api.rs` | Реализация native ABI 3 |
| `include/mma.h` | Публичный C-заголовок ABI 3 |
| `go/` | Go-пакет `github.com/Edestuss0/MMA/go` |
| `examples/` | Примеры серверов на Rust и C |
| `tests/protocol/` | Тесты кодирования и декодирования Framer |
| `.github/workflows/native-release.yml` | Тесты и multi-platform release workflow |
| `README.md` | Англоязычная документация |
| `CHANGELOG.md` | История изменений на английском |
| `CHANGELOG.ru.md` | История изменений на русском |

## Wire-протокол

### Логическая структура кадра

Запрос содержит логические поля:

`opcode`, `version`, `req_id`, `route`, `options`, `payload`.

Ответ содержит `opcode`, `version`, `req_id`, `options` и `payload`; секции route в ответе нет.

Заголовок имеет размер `header_length`. Четыре однобайтовых поля располагаются в заданных позициях. Последние 12 байт содержат три 4-байтовых big-endian значения: `options_len`, `payload_len` и `req_id` в порядке из `big_bytes_config`. В теле находятся route, options и payload в порядке, определённом конфигурацией.

Позиции `*_pos` считаются с единицы. Минимальный `header_length` — 17 байт. По умолчанию `FramerConfig` использует заголовок 17 байт; пример сервера в `examples/example_no_tls.rs` использует пользовательский профиль размером 29 байт.

### FramerConfig

| Поле | Значение |
|---|---|
| `max_message_length` | Максимальный суммарный размер тела (route + options + payload), байты |
| `opcode_pos`, `version_pos`, `route_len_pos`, `options_count_pos` | Позиции однобайтовых полей в заголовке, нумерация с 1; должны быть уникальными и располагаться до 12-байтового суффикса |
| `header_length` | Размер заголовка от 17 до 255 байт |
| `route_order`, `options_order`, `payload_order` | Перестановка `1`, `2`, `3`, задающая порядок секций тела |
| `big_bytes_config.options_len_order` | Номер слота `options_len` в последних 12 байтах |
| `big_bytes_config.payload_len_order` | Номер слота `payload_len` |
| `big_bytes_config.req_id_order` | Номер слота `req_id` |
| `options_key_first` | `true`: сначала key, затем value; `false`: сначала value, затем key |

Обе стороны обязаны использовать полностью одинаковый wire-профиль. Согласования конфигурации во время соединения нет. При несовпадении сервер разбирает байты согласно собственной конфигурации и обычно отклоняет некорректный кадр.

### Opcode

Запросы:

| Значение | Имя | Назначение |
|---:|---|---|
| 1 | `ChannelConnect` | Открыть channel; route должен быть `CHANNEL_CONNECT` |
| 2 | `Once` | Операция запрос/ответ |
| 3 | `ChannelMessage` | Channel-сообщение или явное отключение |

Ответы:

| Значение | Имя | Назначение |
|---:|---|---|
| 1 | `Ok` | Успешный ответ |
| 2 | `BadRequest` | Некорректный запрос |
| 3 | `Unauthorized` | Ошибка аутентификации приложения |
| 4 | `Forbidden` | Ошибка авторизации приложения |
| 5 | `NotFound` | Неизвестный route |
| 6 | `Conflict` | Конфликт состояния соединения |
| 7 | `InternalError` | Ошибка обработчика/сервера |
| 8 | `ChannelMessage` | Сообщение сервера в channel |
| 9 | `Shutdown` | Уведомление об остановке сервера |
| 10 | `ChannelConnected` | Channel успешно открыт |
| 11 | `Timeout` | Истёк request timeout |

Текущий `MMA_VERSION` равен `1`. Он не зависит от версии C ABI.

### Options

Одна option кодируется двумя 16-битовыми big-endian длинами, после которых идут key и value. Длина key/value — 1–65 535 байт; в одном кадре допускается 0–255 options. Пустые key/value отклоняются. Дублирующиеся ключи разрешены на wire и сохраняют порядок; если приложению нужна уникальность, оно должно обеспечить её самостоятельно.

Rust `Request` и `Response` имеют методы для raw, string, boolean и числовых options. Числовые значения используют big-endian представление. Есть методы для signed/unsigned целых 8, 16, 32, 64 и 128 бит, а также `f32` и `f64`.

## Модель соединений

TCP-соединение начинается в состоянии `Fresh` и переходит в один из режимов:

```text
Fresh -- Once ----------> Once
Fresh -- ChannelConnect -> Channel
```

- В режиме `Once` принимается несколько `Once`-запросов. Ответы могут завершаться не по порядку отправки; клиент должен сопоставлять их по `req_id`.
- В режиме `Channel` клиент отправляет кадры `ChannelMessage`, а сервер может отправлять сообщения через channel-очередь.
- `ChannelConnect` обязан использовать зарезервированный route `CHANNEL_CONNECT` (без учёта регистра). Иначе сервер возвращает `BadRequest`, а соединение остаётся в `Fresh`.
- `ChannelMessage` с route `CHANNEL_DISCONNECT` запускает пользовательский disconnect hook, удаляет channel из реестра и закрывает соединение без обычного ответа.
- Запрос типа, не соответствующего уже выбранному режиму соединения, получает ответ о несовпадении состояния.

Контекст соединения сериализует переходы состояний. Обработчики запросов выполняются как in-flight Tokio tasks; их количество ограничивает общий для сервера семафор `max_in_flight`.

Пользовательский disconnect hook не является универсальным уведомлением о закрытии TCP: при внезапном исчезновении клиента (EOF/reset) channel удаляется из реестра, но пользовательский hook не вызывается. Не полагайтесь только на этот hook для освобождения per-connection состояния.

## Конфигурация

### Значения Rust по умолчанию

`Config::default()` в текущем коде задаёт:

| Параметр | Rust default |
|---|---:|
| Адрес | `0.0.0.0:8080` |
| `max_batch` | 255 |
| `max_in_flight` | 1 024 |
| `max_connections` | 1 024 |
| `max_message_length` | 10 000 000 байт |
| `drain_timeout` | 2 с |
| `shutdown_grace` | 10 с |
| `request_timeout` | 10 с |
| `write_timeout` | 10 с |
| `socket_backoff` | 1 мс (максимально допустимо: 1 с) |
| TLS | отключён |

`Config::validate()` отклоняет нулевые лимиты соединений/запросов/batch, порт 0, некорректный FramerConfig, нулевые drain/shutdown/request/write timeout и `socket_backoff` больше одной секунды.

### Значения C и Go по умолчанию

Native C defaults отличаются от `Config::default()` в Rust:

| Параметр | `mma_server_config_default()` |
|---|---:|
| Адрес | `0.0.0.0:8080` |
| `max_batch` | 16 |
| `max_in_flight` | 1 024 |
| `max_connections` | 128 000 |
| `drain_timeout_ms` | 2 000 |
| `shutdown_grace_ms` | 10 000 |
| `request_timeout_ms` | 10 000 |
| `write_timeout_ms` | 10 000 |
| `socket_backoff_us` | 1 000 |
| TLS | отключён |

Go `DefaultServerConfig()` получает эти native defaults. Следовательно, Go-клиент получает C defaults, а не значения `Config::default()` Rust.

Поля C с суффиксом `_ms` задаются в миллисекундах; `socket_backoff_us` — в микросекундах. В Go используются `time.Duration`.

### Динамическая конфигурация

`ServerHandle::change_config`, `mma_server_handle_change_config` и Go `ServerHandle.ChangeConfig` позволяют менять во время работы framing-профиль и `request_timeout`. Адрес привязки, лимиты соединений и in-flight, batch, drain/shutdown/write timeouts, socket backoff и TLS требуют перезапуска и отклоняются текущей реализацией.

TLS задаётся до создания сервера. Нельзя запустить сервер без TLS и рассчитывать включить TLS последующим `ChangeConfig`.

## Rust API

Минимальный сервер:

```rust
use bytes::Bytes;
use MMA::config::config::Config;
use MMA::core::{
    commands::{Request, Response},
    router::Router,
    server::Server,
};

async fn echo(request: Request, mut response: Response) -> Response {
    response.payload = Bytes::clone(&request.payload);
    response
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut server = Server::new(Config::default()).await?;
    let mut router = Router::new();
    router.register_route("ECHO".to_owned(), echo).expect("valid route");
    server.run(router).await
}
```

Для отправки channel-сообщений и изменения конфигурации используйте `ServerHandle`:

- `send_to_channel(id, response).await` ожидает освобождения места в очереди.
- `try_send_to_channel(id, response)` не ждёт и может вернуть ошибку, если очередь назначения заполнена.
- `id == 0` рассылает сообщение всем подключённым channels.

Полный пример маршрутов и channel находится в `examples/example_no_tls.rs`. Для TLS создавайте `Config` с `tls_config: Some(TlsConfig { ... })` до вызова `Server::new`.

## C ABI 3

Публичные объявления находятся в [`include/mma.h`](include/mma.h). Версия runtime ABI возвращается `mma_abi_version()` и сейчас равна `3`; в заголовке также определён `MMA_ABI_VERSION = 3`.

### Единый дескриптор запроса

```c
typedef struct MMA_OptionInfo {
    const uint8_t *key;
    size_t key_len;
    const uint8_t *value;
    size_t value_len;
} MMA_OptionInfo;

typedef struct MMA_RequestInfo {
    const uint8_t *route;
    size_t route_len;
    uint8_t opcode;
    uint8_t version;
    uint32_t request_id;
    const uint8_t *payload;
    size_t payload_len;
    const MMA_OptionInfo *options;
    size_t options_count;
} MMA_RequestInfo;
```

Route callback:

```c
typedef void (*MMA_RouteCallback)(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
);
```

Channel/lifecycle callback:

```c
typedef void (*MMA_ChannelCallback)(
    const MMA_RequestInfo *request,
    uint32_t connection_id,
    void *user_data
);
```

Route callback обязан завершить ответ ровно один раз до своего возврата:

```c
MMA_ResponseInfo response = {
    .opcode = MMA_RESPONSE_OK,
    .payload = request->payload,
    .payload_len = request->payload_len,
    .options = NULL,
    .options_count = 0,
};
int32_t status = mma_request_complete(token, &response);
```

Это иллюстрирует контракт дескриптора; в рабочем коде нужно проверять код возврата и сохранять память ответа действительной до завершения вызова.

### Время жизни и выполнение callbacks

- `MMA_RequestInfo`, указатели route/payload, массив options и указатели key/value заимствованы. Они действительны только до возврата соответствующего callback.
- `MMA_CompletionToken` действует только в контексте и потоке выдавшего его route callback. Нельзя сохранять его, передавать в goroutine или вызывать после возврата callback.
- `mma_request_complete()` копирует данные ответа до возврата, кроме случая, когда указатель и длина payload в точности совпадают с исходным payload запроса: тогда Rust разделяет исходную аллокацию `Bytes`.
- Route/channel/lifecycle callbacks выполняются синхронно на worker-потоках Tokio. Не блокируйте их и не выполняйте в них долгие CPU-операции.
- Channel и lifecycle callbacks — уведомления, они не формируют route-response.
- Не останавливайте и не уничтожайте сервер из его собственного callback. Остановка/уничтожение должны происходить из внешнего потока, чтобы runtime мог завершиться.
- Server handle можно получить только после `mma_server_start() == MMA_OK`. Он имеет независимое владение; не уничтожайте его, пока другой вызов ещё его использует.

ABI 3 удаляет старый retained-request API (`MMA_Request`, `mma_request_retain/release`, getters), opaque response construction (`MMA_Response`, `mma_response_new`, setters) и асинхронное завершение route после возврата callback. C-приложения необходимо пересобрать с соответствующим ABI 3 header и библиотекой.

## Go API

Go-модуль находится в корне репозитория:

```go
module github.com/Edestuss0/MMA

go 1.25.5
```

Путь импорта пакета:

```go
import cabi "github.com/Edestuss0/MMA/go"
```

Требуется Go 1.25.5 или новее согласно текущему `go.mod`. Binding использует `github.com/ebitengine/purego` и соответствующую native-библиотеку ABI 3. Loader поддерживает цели Windows amd64, Linux amd64, macOS amd64 и macOS arm64.

### Минимальный Go-сервер

```go
package main

import (
    "log"

    cabi "github.com/Edestuss0/MMA/go"
)

func main() {
    config, err := cabi.DefaultServerConfig()
    if err != nil { log.Fatal(err) }

    server, err := cabi.NewServer(config)
    if err != nil { log.Fatal(err) }
    defer server.Close()

    if err := server.RegisterRoute("ECHO", func(
        request *cabi.RequestInfo,
        response *cabi.ResponseBuilder,
    ) error {
        // Тот же borrowed payload pointer: native completion повторно использует Rust Bytes.
        return response.SetPayload(request.Payload)
    }); err != nil {
        log.Fatal(err)
    }

    if err := server.Start(); err != nil { log.Fatal(err) }

    port, err := server.BoundPort()
    if err != nil { log.Fatal(err) }
    log.Printf("MMA listening on :%d", port)

    // Удерживайте процесс активным; Stop/Close вызывайте из управляющей goroutine.
    select {}
}
```

Для TLS используйте `NewServerWithTLS(config, cabi.TLSConfig{CertificatePath: ..., KeyPath: ..., HandshakeTimeout: ...})`.

### Модель запросов и ответов Go

- `RequestInfo` — единственное публичное представление запроса. `Route`, `Payload` и `Options` в синхронных callbacks являются borrowed views. Считайте `Payload` read-only.
- Вызывайте `request.Clone()` до сохранения запроса, изменения байтов payload или передачи данных в другую goroutine. `Clone()` создаёт принадлежащие Go данные.
- `RouteHandler`: синхронная функция `func(*RequestInfo, *ResponseBuilder) error`. Она обязана сформировать ответ до возврата.
- `ChannelHandler` синхронен и возвращает ошибку для логирования/диагностики; route-response он не формирует.
- `RegisterAsyncChannelHandler` и async lifecycle registrations клонируют запрос и запускают каждый callback в Go goroutine. Это не ограниченный worker pool. Для высокой нагрузки используйте bounded application queue и явную политику перегрузки.
- В ABI 3 нет асинхронного route handler. Отложенное завершение route потребовало бы отдельного native deferred-completion контракта; сохранять `RequestInfo` или `CompletionToken` нельзя.
- `ResponseBuilder.SetPayload(request.Payload)` может использовать zero-copy ECHO path, если указатель и длина не изменились. Короткие payload можно сохранить во встроенном буфере; остальные данные Rust копирует при completion.
- `ResponseBuilder.SetPayloadString` позволяет не конвертировать Go string в `[]byte`; строка должна оставаться живой до синхронного native completion (builder обеспечивает это).
- `ResponseBuilder.AddOption` хранит native descriptors для строк options; Go удерживает исходные строки до completion.

### Поиск native-библиотеки

Укажите `MMA_NATIVE_DIR`, если библиотека находится вне стандартных путей поиска:

PowerShell:

```powershell
$env:MMA_NATIVE_DIR = "E:\projects\messanger\MMA\target\release"
go run .\cmd\server
```

Loader сначала разрешает `mma_abi_version` и отклоняет всё, кроме ABI 3, до загрузки остальных символов. Библиотека из релиза `v0.2.1` использует ABI 2 и несовместима с текущим Go-пакетом. Если `MMA_NATIVE_DIR` не задан, loader выбирает версионный GitHub Release asset по `MMA_NATIVE_VERSION` или Go build information, кеширует его и проверяет SHA-256. Если build information недоступна, используется `latest`; поэтому для локальной разработки нужно задавать `MMA_NATIVE_DIR` с каталогом, содержащим только что собранную совместимую библиотеку. `MMA_NATIVE_REFRESH=1` принудительно обновляет кешированный asset `latest`.

Полный справочник Go API, конфигурации, lifecycle, ошибок и примеров находится в [`go/README.md`](go/README.md).

## Семантика доставки в каналы

У каждого channel-соединения есть ограниченная очередь на 256 response.

- Ненулевой ID отправляет сообщение только в конкретный channel. Неизвестный ID, закрытая или заполненная очередь приводят к ошибке.
- ID `0` выполняет broadcast всем зарегистрированным channels.
- Rust `send_to_channel()` последовательно ожидает каждую channel-очередь. Медленный клиент или клиент, не читающий данные, может задержать broadcast для остальных.
- `try_send_to_channel()` и неблокирующая отправка через C/Go handle не ждут. Broadcast может быть принят только частью получателей; возвращается ошибка, но уже поставленные в очередь сообщения не отзываются.
- Очередь channel не является durable storage. Нет retry, replay или гарантии exactly-once.

Channel ID не может быть нулём; повторная регистрация уже занятого ID отклоняется.

## Безопасность и эксплуатационные ограничения

- TLS необязателен и работает на стороне сервера. Встроенной клиентской аутентификации, аутентификации/авторизации приложения и replay-защиты нет.
- Используйте доверенную цепочку сертификатов и проверяйте server name на стороне клиента. Не коммитьте private keys.
- Настройка layout — обфускация, не шифрование. Без TLS трафик читаем.
- Route проверяется как UTF-8; payload и option values — raw bytes. Считайте все клиентские данные недоверенными.
- `request_timeout` ограничивает async handler work, но не может прервать синхронный foreign callback, пока тот исполняется без yield. Блокирующий C/Go callback занимает worker Tokio.
- `write_timeout` ограничивает операции response writer. Отдельного общего idle/read timeout и глобального лимита bytes-in-flight нет.
- Медленный читатель channel может создавать backpressure для broadcast.

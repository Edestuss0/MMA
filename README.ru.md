<div align="center">

# MMA Server Library

**Библиотека Rust для реализации серверных приложений с C ABI и Go bindings.**

[English](README.md) · [Русский](README.ru.md)

</div>

MMA — библиотека для создания серверных приложений на базе серверной среды MMA. Основная реализация написана на Rust и использует Tokio для асинхронной сетевой работы. Приложение может напрямую использовать Rust API, подключаться через C ABI или использовать Go-пакет, построенный поверх этого ABI.

Этот документ описывает библиотеку серверной части, её жизненный цикл, конфигурацию, обработчики и интеграцию через C ABI. Он не является руководством по клиентской части или спецификацией сетевого формата.

## Содержание

- [Возможности](#возможности)
- [Структура репозитория](#структура-репозитория)
- [Требования](#требования)
- [Сборка Rust-библиотеки](#сборка-rust-библиотеки)
- [Rust API](#rust-api)
  - [Минимальный сервер](#минимальный-rust-сервер)
  - [Маршрутизатор и обработчики](#маршрутизатор-и-обработчики)
  - [Channel handlers и отправка от сервера](#channel-handlers-и-отправка-от-сервера)
  - [Жизненный цикл сервера](#жизненный-цикл-сервера)
- [Конфигурация](#конфигурация)
  - [Значения Rust по умолчанию](#значения-rust-по-умолчанию)
  - [Поля конфигурации](#поля-конфигурации)
  - [Динамическое изменение конфигурации](#динамическое-изменение-конфигурации)
  - [TLS](#tls)
  - [Логирование](#логирование)
- [Руководство по C ABI](#руководство-по-c-abi)
  - [Сборка и подключение C-приложения](#сборка-и-подключение-c-приложения)
  - [Жизненный цикл C-сервера](#жизненный-цикл-c-сервера)
  - [Структуры C ABI](#структуры-c-abi)
  - [Экспортируемые функции](#экспортируемые-функции)
  - [Callbacks и владение памятью](#callbacks-и-владение-памятью)
  - [Завершение обработки запроса](#завершение-обработки-запроса)
  - [C ServerHandle](#c-serverhandle)
  - [Коды возврата C ABI](#коды-возврата-c-abi)
- [Go bindings](#go-bindings)
- [Ограничения и эксплуатационные замечания](#ограничения-и-эксплуатационные-замечания)
- [Тесты и CI](#тесты-и-ci)
- [Версионирование](#версионирование)

## Возможности

- Асинхронная TCP-серверная среда на базе Tokio.
- Регистрация прикладных обработчиков через `Router`.
- Раздельные обработчики обычных запросов, channel-сообщений и событий жизненного цикла channel-соединений.
- Управление состоянием каждого соединения и общие лимиты активных соединений и одновременно обрабатываемых запросов.
- Ограниченные исходящие очереди для channel-соединений.
- Отправка сообщений клиентам со стороны сервера через `ServerHandle`.
- Необязательный TLS на стороне сервера с использованием `tokio-rustls`.
- Динамическое изменение тех параметров, которые поддерживаются `ServerHandle::change_config`.
- Rust API, C ABI и Go bindings на основе `purego` (Go-пакет не требует CGO).
- Публикация native-артефактов для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64.

Библиотека предоставляет серверную среду и интерфейсы интеграции. Аутентификация, авторизация, проверка прикладных данных, хранение данных, бизнес-логика и прикладные ограничения частоты запросов остаются ответственностью приложения.

## Структура репозитория

| Путь | Назначение |
|---|---|
| `src/config/` | Конфигурации сервера, TLS, логирования и Framer |
| `src/core/server.rs` | Создание Rust-сервера, приём соединений и остановка |
| `src/core/router.rs` | Регистрация и диспетчеризация route/channel handlers |
| `src/core/handle.rs` | Динамическое изменение конфигурации и отправка в каналы |
| `src/core/channel_hub.rs` | Реестр активных channel-соединений и исходящих очередей |
| `src/core/commands.rs` | Публичные типы запросов/ответов и вспомогательные методы |
| `src/network/` | Состояние соединения, обработка запросов и отправка ответов |
| `src/protocol/framer.rs` | Внутренняя реализация кодирования и декодирования кадров |
| `src/c_api.rs` | Реализация native C ABI (ABI 4) |
| `include/mma.h` | Публичный заголовок для C и C++ |
| `go/` | Go-пакет `github.com/Edestuss0/MMA/go` (`package cabi`) |
| `examples/` | Rust- и C-примеры с TLS и без TLS |
| `tests/` | Rust-тесты |
| `.github/workflows/native-release.yml` | CI Rust/C/C++/Go и публикация native-артефактов |
| `CHANGELOG.md`, `CHANGELOG.ru.md` | История изменений на английском и русском |
| `MMA_PROJECT_AUDIT_RU.md` | Технический аудит снимка репозитория, использованного для обновления документации |

## Требования

| Компонент | Требование |
|---|---|
| Rust-библиотека | Stable Rust, edition 2024 |
| C-приложение | Компилятор с поддержкой C11 |
| C++-приложение | Компилятор с поддержкой C++17; заголовок использует `extern "C"` guards |
| Go-пакет | Go 1.25.5 или более новая версия, совместимая с директивой `go` модуля |
| Native loader Go | `purego`; CGO toolchain не требуется |

Go loader автоматически загружает бинарные файлы для `windows/amd64`, `linux/amd64`, `darwin/amd64` и `darwin/arm64`. Для других целей можно использовать локально собранную native-библиотеку, если ABI и callback-механизм совместимы; автоматический downloader такие цели не публикует.

## Сборка Rust-библиотеки

Из корня репозитория:

```bash
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo build --locked --release --lib
cargo build --locked --release --examples
```

Библиотека собирается как `rlib`, `cdylib` и `staticlib`:

```toml
[lib]
crate-type = ["rlib", "cdylib", "staticlib"]
```

Обычно в Release-сборке создаются `libMMA.so` в Linux, `libMMA.dylib` в macOS, а в Windows — `MMA.dll` и import library для MSVC. Публичный C-заголовок находится в `include/mma.h`.

## Rust API

Rust API доступен через публичные модули `config`, `core` и `protocol`. Типичный сценарий: создать `Config`, сконструировать `Server`, зарегистрировать обработчики в `Router`, затем запустить сервер.

### Минимальный Rust-сервер

Для приложения, подключающего библиотеку через path dependency:

```toml
[dependencies]
MMA = { path = "../MMA" }
bytes = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Минимальный обработчик:

```rust
use std::error::Error;

use MMA::config::config::Config;
use MMA::core::router::Router;
use MMA::core::server::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let config = Config {
        address: "127.0.0.1:8080".parse()?,
        ..Config::default()
    };

    let mut server = Server::new(config).await?;
    let mut router = Router::new();

    router.register_route("echo".to_owned(), |request, mut response| async move {
        response.payload = request.payload;
        response
    })?;

    server.run(router).await?;
    Ok(())
}
```

`Server::new` проверяет конфигурацию и сразу привязывает TCP listener. Поэтому ошибка может возникнуть ещё до вызова `run`, например если адрес уже занят. После этого `run` принимает соединения и работает до Ctrl+C либо отмены серверного cancellation token.

### Маршрутизатор и обработчики

`Router::new()` создаёт пустой маршрутизатор. Регистрируй обработчики до передачи `Router` в `Server::run` или `Server::run_until`.

#### Обычный route

```rust
router.register_route("calculate".to_owned(), |request, mut response| async move {
    let Some(input) = request.payload_str() else {
        response.set_status(MMA::core::commands::ResponseOpcode::BadRequest);
        response.payload = bytes::Bytes::from("Expected UTF-8 input");
        return response;
    };

    response.payload = bytes::Bytes::from(input.to_uppercase());
    response
})?;
```

Обработчик получает принадлежащий ему `Request` и начальный `Response`. Он возвращает `Future<Output = Response>`. Замыкание и возвращаемый future должны удовлетворять ограничениям `Send + Sync + 'static`, которые требует маршрутизатор.

Если route не найден, сервер возвращает `NotFound`. Паника обработчика перехватывается в пути обработки запроса и преобразуется в поведение внутренней ошибки. Прикладной код всё равно должен самостоятельно проверять входные данные и явно обрабатывать ожидаемые ошибки.

`Request` предоставляет:

- `headers` — метаданные запроса;
- `route: Bytes` — имя выбранного маршрута;
- `payload: Bytes` — полезные данные запроса;
- `options: Vec<(Bytes, Bytes)>` — параметры запроса.

Вспомогательные методы включают `payload_str`, `get_option_raw`, `get_option_str`, `get_option_bool` и типизированные числовые getter-методы (`i8`/`u8`, `i16`/`u16`, `i32`/`u32`, `i64`/`u64`, `i128`/`u128`, `f32`, `f64`). Числовые значения интерпретируются в big-endian порядке байтов. Методы возвращают `Option`; отсутствие или некорректное значение не приводит к panic.

`Response::new(request_id, route)` создаёт ответ со статусом успешного выполнения по умолчанию. Ответ можно изменить через публичные поля и методы:

- `set_status(ResponseOpcode)`;
- `set_payload(Bytes)`;
- `set_route(Bytes)`;
- `set_option_raw`, `set_option_str`, `set_option_bool`;
- типизированные setter-методы для целых чисел и чисел с плавающей точкой.

Если добавить option с уже существующим ключом, предыдущее значение будет заменено, а не дополнено вторым значением с тем же ключом.

Имена маршрутов должны быть непустыми и занимать не более 255 байт UTF-8. Дубликаты запрещены как среди обычных route, так и между обычными route и channel handlers. Зарезервированные имена `CHANNEL_CONNECT` и `CHANNEL_DISCONNECT` нельзя регистрировать как прикладные маршруты.

### Channel handlers и отправка от сервера

Используй `register_channel_handler` для прикладных сообщений, получаемых через установленное channel-соединение:

```rust
let handle = server.handle();

router.register_channel_handler("chat_send".to_owned(), {
    let handle = handle.clone();

    move |request, connection_id| {
        let handle = handle.clone();
        async move {
            let mut response = MMA::core::commands::Response::new(
                request.headers.req_id,
                bytes::Bytes::from_static(b"chat_send"),
            );
            response.payload = request.payload;

            // Пример: отправка исходному соединению.
            let _ = handle.send_to_channel(connection_id, response).await;
        }
    }
})?;
```

Channel handler возвращает `()`: успешная обработка channel-сообщения не создаёт обычный route response. При этом неизвестный channel route или отклонённый запрос всё ещё могут привести к ответу об ошибке.

Lifecycle hooks регистрируются отдельно:

```rust
router.register_on_channel_connect_handler(|_request, connection_id| async move {
    tracing::info!(connection_id, "Channel connected");
});

router.register_on_channel_disconnect_handler(|_request, connection_id| async move {
    tracing::info!(connection_id, "Channel disconnected");
});
```

Connect hook выполняется в ходе настройки channel-соединения. Disconnect hook связан с явной обработкой channel-disconnect. При транспортном закрытии соединение также удаляется из hub, но текущий cleanup path не гарантирует вызов пользовательского disconnect hook для каждого варианта транспортного сбоя. Если приложению необходимо гарантированное уведомление о завершении соединения, это ограничение нужно учитывать.

`ServerHandle` предоставляет два исходящих метода:

```rust
handle.send_to_channel(connection_id, response).await?;
handle.try_send_to_channel(connection_id, response)?;
```

- Ненулевой ID адресует одно активное channel-соединение.
- ID `0` означает broadcast всем зарегистрированным channel-соединениям.
- `send_to_channel` ожидает доступности места в очереди. Broadcast выполняется последовательно, поэтому заполненная очередь одного соединения может задержать отправку последующим.
- `try_send_to_channel` не ожидает освобождения очереди. Broadcast может быть частичным; при отказе одной или нескольких очередей метод возвращает ошибку с количеством принятых сообщений и общим числом получателей.

У каждого channel-соединения сейчас есть ограниченная исходящая очередь ёмкостью 256 сообщений. Заполнение очереди создаёт backpressure; это не постоянное хранилище. Библиотека не сохраняет сообщения для отключённых клиентов.

### Жизненный цикл сервера

`Server` предоставляет следующие методы:

| Метод | Поведение |
|---|---|
| `Server::new(config).await` | Проверить конфигурацию и привязать TCP listener |
| `Server::from_listener(config, listener)` | Создать сервер вокруг уже привязанного Tokio listener |
| `server.handle()` | Получить clonable handle для изменения конфигурации и отправки в каналы |
| `server.local_addr()` | Получить локальный адрес listener |
| `server.run(router).await` | Работать до Ctrl+C или отмены сервера |
| `server.run_until(router, shutdown).await` | Работать до завершения переданного future либо отмены сервера |
| `server.shutdown_token()` | Получить cancellation token |
| `server.shutdown_server()` | Отменить серверный stop token |

Listener создаётся до начала приёма соединений. Зарегистрируй все маршруты перед вызовом `run`/`run_until`. Затем `Router` совместно используется активными соединениями.

## Конфигурация

Основной тип конфигурации — `MMA::config::config::Config`. Начинай с `Config::default()` и меняй только параметры, необходимые приложению. Метод `Config::validate()` также публичный.

### Значения Rust по умолчанию

`Config::default()` использует следующие значения:

| Параметр | Значение по умолчанию |
|---|---:|
| Address | `0.0.0.0:8080` |
| `max_batch` | `255` |
| `max_in_flight` | `1_024` |
| `max_connections` | `1_024` |
| `drain_timeout` | `2s` |
| `shutdown_grace` | `10s` |
| `request_timeout` | `10s` |
| `write_timeout` | `10s` |
| `socket_backoff` | `1ms` |
| TLS | Выключен |
| Logging | Включён, `WARN`, target отображается, ANSI выключен, lossy-очередь ёмкостью `32_768` |

**Значения C ABI отличаются от Rust defaults.** `mma_server_config_default()` задаёт `max_batch = 16`, `max_in_flight = 1_024` и `max_connections = 128_000`. Go `DefaultServerConfig()` получает именно C ABI defaults. Не считай лимиты Rust и C/Go взаимозаменяемыми.

### Поля конфигурации

| Поле | Назначение и поведение |
|---|---|
| `address` | Локальный IP-адрес и TCP-порт. Используй IP socket address; C ABI не выполняет DNS resolution. |
| `frame_config` | Конфигурация, передаваемая внутреннему компоненту обработки кадров запросов и ответов. Используй default, если только клиентские приложения не настроены согласованно с сервером. Бинарное представление здесь не описывается. |
| `max_batch` | Максимальное количество ответов, которое writer пытается отправить одной batch-операцией перед flush. Должно быть больше нуля. |
| `max_in_flight` | Общий лимит semaphore на одновременно обрабатываемые запросы. Должен быть больше нуля. |
| `max_connections` | Максимальное число принятых активных соединений. Если свободного permit нет, новые сокеты закрываются. Должен быть больше нуля. |
| `drain_timeout` | Максимальное время ожидания завершения writer при очистке соединения. |
| `shutdown_grace` | Grace period для незавершённых задач при остановке сервера. |
| `request_timeout` | Максимальное время обработки запроса. |
| `write_timeout` | Таймаут batch/flush и закрытия writer. |
| `socket_backoff` | Задержка перед повторной попыткой после ошибки accept. Должна быть ненулевой и не превышать одну секунду. |
| `tls_config` | `None` отключает TLS; `Some(TlsConfig)` включает TLS на стороне сервера. |
| `logging_config` | Начальные настройки фильтра логирования и non-blocking writer. Текущие ограничения описаны в разделе [Логирование](#логирование). |

Таймауты должны быть ненулевыми. `max_batch`, `max_in_flight`, `max_connections` и лимит размера сообщения также должны содержать допустимые ненулевые значения. При некорректной конфигурации ошибка возвращается до запуска сервера.

### Динамическое изменение конфигурации

Получи handle и передай полную новую конфигурацию:

```rust
let handle = server.handle();
let mut next = current_config.clone();
next.request_timeout = std::time::Duration::from_secs(15);

handle.change_config(next)?;
```

`change_config` проверяет новую конфигурацию и отклоняет изменение полей, для которых необходимо пересоздать серверные ресурсы.

Текущая реализация применяет во время работы:

- `frame_config`;
- `request_timeout`.

После создания сервера нельзя менять следующие параметры:

- `address`;
- `max_connections` и `max_in_flight`;
- `max_batch`;
- `write_timeout`;
- `socket_backoff`;
- `drain_timeout` и `shutdown_grace`;
- `tls_config`.

`logging_config` пока не подключён к runtime watcher логирования. Не рассчитывай, что изменение этого поля через `change_config` перенастроит уже инициализированный logger. В этой версии настройки логирования следует считать стартовыми.

Listener, semaphores, TLS acceptor и writer создаются на основе стартовой конфигурации. Поэтому соответствующие параметры нельзя менять через handle.

Обновление `frame_config` доставляется существующим соединениям через Tokio `watch` и локальное состояние Framer каждого соединения. Приложение должно координировать переход со своими клиентами: `watch` распространяет последнее значение конфигурации, но не является протокольным handshake-подтверждением перехода.

### TLS

Пример Rust-конфигурации:

```rust
use std::time::Duration;
use MMA::config::config::{Config, TlsConfig};

let config = Config {
    tls_config: Some(TlsConfig {
        tls_certificate_path: "./certs/server.crt".to_owned(),
        tls_key_path: "./certs/server.key".to_owned(),
        tls_handshake_timeout: Duration::from_secs(10),
    }),
    ..Config::default()
};
```

Серверный процесс читает сертификат и закрытый ключ. Текущая TLS-конфигурация использует только аутентификацию сервера (`with_no_client_auth`): клиентские сертификаты не запрашиваются и не проверяются. Handshake timeout должен быть ненулевым. Ошибки чтения сертификата/ключа возвращаются при создании сервера.

### Логирование

`LoggingConfig` содержит следующие поля:

| Поле | Значение |
|---|---|
| `enabled` | Включить или отключить принимаемые события |
| `level` | `Error`, `Warn`, `Info`, `Debug` или `Trace` |
| `show_target` | Показывать target/модуль события |
| `ansi` | Включить ANSI-форматирование |
| `queue_capacity` | Ёмкость очереди non-blocking writer; должна быть ненулевой |
| `lossy` | Разрешить отбрасывать события вместо блокировки producer при заполнении очереди |

Текущая реализация `init_logging` записывает события в stdout. Она устанавливает глобальный Subscriber из `Server::run_until`, поэтому логирование не является функцией отдельного соединения и Subscriber может быть установлен только один раз в процессе.

**Известное ограничение реализации:** `init_logging` возвращает `LoggingRuntime`, содержащий `WorkerGuard`, однако `Server::run_until` сейчас проверяет только `is_err()` и не сохраняет возвращённый `LoggingRuntime`. Поэтому guard уничтожается сразу после инициализации. Для корректного жизненного цикла non-blocking worker guard должен храниться до завершения приложения. Кроме того, runtime-изменение `LoggingConfig` пока не подключено к `watch`. До исправления этих пунктов не полагайся на non-blocking logging и динамическое переключение уровня в production.

## Руководство по C ABI

Публичный native-интерфейс определён в [`include/mma.h`](include/mma.h). Текущая версия runtime ABI — **4**. Всегда сверяй `mma_abi_version()` с `MMA_ABI_VERSION`; не смешивай заголовок и native-библиотеку разных ABI-версий.

### Сборка и подключение C-приложения

Собери shared library:

```bash
cargo build --locked --release --lib
```

Пример для Linux:

```bash
cc -std=c11 -Wall -Wextra -Wpedantic -Werror \
  -I include examples/example_no_tls.c \
  -L target/release \
  -Wl,-rpath,"$PWD/target/release" \
  -lMMA -pthread \
  -o target/example_no_tls
```

В репозитории есть `examples/example_no_tls.c` и `examples/example_with_tls.c`. CI компилирует оба примера с ABI 4 и проверяет совместимость `mma.h` с C++17.

### Жизненный цикл C-сервера

Типичный порядок действий:

1. Вызвать `mma_abi_version()` и сравнить результат с `MMA_ABI_VERSION`.
2. Инициализировать `MMA_ServerConfig` через `mma_server_config_default()`.
3. Изменить необходимые поля. Если TLS выключен, установить `tls_config = NULL`.
4. Вызвать `mma_server_create()`.
5. Зарегистрировать все route-, channel- и lifecycle-callbacks.
6. Вызвать `mma_server_start()`.
7. После успешного запуска при необходимости получить `MMA_ServerHandle` через `mma_server_get_handle()` для server push или динамического изменения конфигурации.
8. При остановке вызвать `mma_server_stop()` из потока приложения, затем `mma_server_destroy_checked()` (либо `mma_server_destroy()`, если контекст заведомо допустим).
9. Уничтожить каждый отдельно полученный `MMA_ServerHandle` через `mma_server_handle_destroy()` после завершения всех операций с ним.

`mma_server_create()` создаёт opaque server object; C ABI привязывает listener и запускает Tokio runtime во время `mma_server_start()`. C ABI владеет runtime thread. C/C++ приложению не нужно создавать собственный Tokio runtime.

Компактный пример жизненного цикла:

```c
#include "mma.h"
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static void echo_route(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
) {
    (void)user_data;

    MMA_ResponseInfo response = {0};
    response.opcode = MMA_RESPONSE_OK;
    response.route = request->route;
    response.route_len = request->route_len;
    response.payload = request->payload;
    response.payload_len = request->payload_len;
    response.options = request->options;
    response.options_count = request->options_count;

    int32_t status = mma_request_complete(token, &response);
    if (status != MMA_OK) {
        fprintf(stderr, "mma_request_complete failed: %d\n", (int)status);
    }
}

int main(void) {
    MMA_ServerConfig config;
    MMA_Server *server = NULL;

    if (mma_abi_version() != MMA_ABI_VERSION) {
        return 1;
    }
    if (mma_server_config_default(&config) != MMA_OK) {
        return 1;
    }

    config.bind_ip = "127.0.0.1";
    config.port = 8080;

    if (mma_server_create(&config, &server) != MMA_OK) {
        return 1;
    }
    if (mma_server_register_route(
            server, (const uint8_t *)"echo", 4, echo_route, NULL) != MMA_OK) {
        mma_server_destroy(server);
        return 1;
    }
    if (mma_server_start(server) != MMA_OK) {
        mma_server_destroy(server);
        return 1;
    }

    /* Здесь приложение ожидает свой сигнал остановки. */

    int32_t stop_status = mma_server_stop(server);
    int32_t destroy_status = mma_server_destroy_checked(server);
    return stop_status == MMA_OK && destroy_status == MMA_OK ? 0 : 1;
}
```

Пример намеренно завершает обработчик только после вызова `mma_request_complete`. В реальном приложении вместо комментария ожидания остановки нужно подключить собственный механизм сигнала или управления жизненным циклом.

### Значения C ABI по умолчанию

Всегда вызывай `mma_server_config_default()` и изменяй возвращённую структуру, вместо создания нулевой структуры, если только ты намеренно не заполняешь все обязательные поля.

Текущие значения C ABI:

| Поле | Значение |
|---|---:|
| `bind_ip` / `port` | `0.0.0.0:8080` |
| `max_batch` | `16` |
| `max_in_flight` | `1_024` |
| `max_connections` | `128_000` |
| `drain_timeout_ms` | `2_000` |
| `shutdown_grace_ms` | `10_000` |
| `request_timeout_ms` | `10_000` |
| `write_timeout_ms` | `10_000` |
| `socket_backoff_us` | `1_000` |
| `logging_config.queue_capacity` | `32_768` |
| `logging_config.enabled` | `1` |
| `logging_config.level` | `2` (`WARN`) |
| `logging_config.show_target` | `1` |
| `logging_config.ansi` | `0` |
| `logging_config.lossy` | `1` |
| TLS | Выключен (`NULL`) |

`mma_server_create()` проверяет указатели, IP-адрес, TLS-настройки, значения логирования, лимиты и конфигурацию внутреннего компонента кадров.

### Структуры C ABI

Ниже перечислены основные структуры публичного заголовка. Для точного layout, типов полей и обязательных правил владения всегда используй `include/mma.h` как нормативный источник.

| Структура | Назначение |
|---|---|
| `MMA_ServerConfig` | Параметры listener, лимиты, таймауты и вложенные настройки |
| `MMA_TLSConfig` | Пути к сертификату и закрытому ключу, timeout TLS handshake |
| `MMA_LoggingConfig` | Начальный уровень и настройки вывода событий |
| `MMA_FramerConfig` | Параметры внутреннего компонента обработки кадров |
| `MMA_BigBytesConfig` | Вложенные числовые настройки Framer |
| `MMA_OptionInfo` | Параметры одного option: указатели key/value и их длины |
| `MMA_RequestInfo` | Borrowed descriptor входящего запроса |
| `MMA_ResponseInfo` | Descriptor ответа, передаваемого библиотеке |
| `MMA_Server` | Opaque handle серверного объекта |
| `MMA_ServerHandle` | Opaque handle для операций с работающим сервером |
| `MMA_CompletionToken` | Callback-scoped token завершения route-запроса |

Основные публичные поля:

| Структура | Поля | Значение |
|---|---|---|
| `MMA_ServerConfig` | `bind_ip`, `port` | IP-адрес listener и TCP-порт; `port = 0` просит ОС выбрать свободный порт. |
| `MMA_ServerConfig` | `tls_config` | Необязательный указатель на `MMA_TLSConfig`; `NULL` отключает TLS. |
| `MMA_ServerConfig` | `drain_timeout_ms`, `shutdown_grace_ms`, `request_timeout_ms`, `write_timeout_ms` | Таймауты в миллисекундах. |
| `MMA_ServerConfig` | `socket_backoff_us` | Задержка перед повтором accept после ошибки, в микросекундах. |
| `MMA_ServerConfig` | `framer` | Параметры внутреннего компонента обработки кадров. |
| `MMA_ServerConfig` | `max_batch`, `max_in_flight`, `max_connections` | Размер пакета отправки и серверные лимиты параллельной обработки/соединений. |
| `MMA_ServerConfig` | `logging_config` | Начальная конфигурация логирования. |
| `MMA_TLSConfig` | `tls_certificate_path`, `tls_key_path`, `tls_handshake_timeout` | Пути к PEM-сертификату и закрытому ключу; timeout handshake в миллисекундах. |
| `MMA_LoggingConfig` | `queue_capacity`, `enabled`, `level`, `show_target`, `ansi`, `lossy` | Очередь non-blocking writer и начальные настройки фильтра/форматирования. Boolean-поля представлены `uint8_t` со значениями `0` или `1`. |
| `MMA_OptionInfo` | `key`, `value`, `key_len`, `value_len` | Borrowed byte views одной опции; длины имеют тип `uint16_t`. |
| `MMA_RequestInfo` | `route`, `payload`, `options` | Borrowed-указатели на данные запроса и массив дескрипторов опций. |
| `MMA_RequestInfo` | `payload_len`, `request_id`, `route_len`, `opcode`, `version`, `options_count` | Метаданные запроса и длины. |
| `MMA_ResponseInfo` | `route`, `payload`, `options`, `payload_len`, `opcode`, `route_len`, `options_count` | Данные и метаданные ответа, передаваемого при завершении запроса или отправке в channel. |

Типы callback-функций:

```c
typedef void (*MMA_RouteCallback)(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
);

typedef void (*MMA_ChannelCallback)(
    const MMA_RequestInfo *request,
    uint32_t connection_id,
    void *user_data
);
```

`bind_ip` должен содержать IP-литерал; native layer не выполняет DNS-разрешение имён. `mma_server_create()` копирует строки конфигурации в собственные native-строки, поэтому память `bind_ip` и путей TLS должна оставаться действительной только на время этого вызова. У `user_data` другой срок жизни: он принадлежит приложению и должен существовать, пока возможен вызов callback.

Все поля `MMA_ServerConfig`, заканчивающиеся на `_ms`, задаются в миллисекундах. `socket_backoff_us` задаётся в микросекундах. `MMA_TLSConfig.tls_handshake_timeout` также задаётся в миллисекундах. `port` имеет тип `uint16_t`; при `port = 0` фактический порт после запуска можно получить через `mma_server_local_port()`.

Значения C ABI по умолчанию отличаются от `Config::default()` Rust API. Актуальные значения, возвращаемые `mma_server_config_default()`, перечислены выше.

Поле `tls_config` в `MMA_ServerConfig` является необязательным указателем: `NULL` отключает TLS. Для `MMA_RequestInfo` указатели на route, payload и options являются borrowed views и действительны только до возврата соответствующего callback. `MMA_CompletionToken` имеет ещё более узкую область действия: его можно использовать только внутри route callback и только в том потоке, в котором этот callback был вызван.

### Экспортируемые функции

| Функция | Назначение |
|---|---|
| `mma_abi_version()` | Возвращает версию native ABI (`4`) |
| `mma_server_config_default(out)` | Заполняет конфигурацию сервера значениями по умолчанию |
| `mma_server_create(config, out)` | Создаёт opaque server object |
| `mma_server_register_route(...)` | Регистрирует route callback до запуска |
| `mma_server_register_channel_handler(...)` | Регистрирует прикладной channel callback до запуска |
| `mma_server_register_on_channel_connect_handler(...)` | Регистрирует callback подключения к channel |
| `mma_server_register_on_channel_disconnect_handler(...)` | Регистрирует callback отключения от channel |
| `mma_server_start(server)` | Запускает native runtime и listener |
| `mma_server_local_port(server, out)` | Возвращает фактический TCP-порт listener |
| `mma_server_get_handle(server, out)` | Получает отдельно владеемый handle после успешного запуска |
| `mma_request_complete(token, response)` | Завершает текущий route callback |
| `mma_server_handle_send_to_channel(...)` | Неблокирующая отправка в channel; ID `0` означает broadcast |
| `mma_server_handle_change_config(...)` | Запрашивает разрешённое runtime-изменение конфигурации |
| `mma_server_handle_destroy(handle)` | Уничтожает отдельно полученный handle |
| `mma_server_stop(server)` | Запрашивает остановку и присоединяется к runtime thread |
| `mma_server_destroy_checked(server)` | Останавливает и уничтожает сервер с проверкой callback context |
| `mma_server_destroy(server)` | Упрощённая функция уничтожения; игнорирует код checked-вызова |

### Callbacks и владение памятью

Контракт C ABI требует строгого соблюдения времени жизни данных:

- Route callbacks получают `MMA_CompletionToken *`, `const MMA_RequestInfo *` и `user_data`.
- Channel и lifecycle callbacks получают `const MMA_RequestInfo *`, `connection_id` и `user_data`.
- Все callbacks выполняются синхронно на Tokio runtime worker. Они должны быть короткими и неблокирующими. Блокирующий C-код занимает runtime worker; `request_timeout` не может принудительно прервать заблокированный foreign callback.
- Указатели на request descriptor, option descriptors, route/payload buffers и completion token являются borrowed. Они действительны только до возврата текущего callback.
- Не сохраняй указатели на запрос и не передавай их в другой поток. Скопируй необходимые данные до возврата.
- `user_data` не принадлежит MMA и не освобождается библиотекой. Объект должен оставаться действительным всё время, пока callbacks могут выполняться; конкурентный доступ должен синхронизироваться приложением.
- Нельзя выбрасывать C++ exceptions или выполнять unwind через границу callback.
- Route callback должен вызвать `mma_request_complete()` ровно один раз до возврата. Вызов из другого потока или вне активного callback возвращает `MMA_CALLBACK_CONTEXT`.
- Channel и lifecycle callbacks являются уведомлениями и не завершают route response.

`MMA_ResponseInfo` — borrowed descriptor. Библиотека потребляет его route, payload и options во время вызова `mma_request_complete()` или функции отправки в channel. Stack-owned descriptor допустим, если данные, на которые он указывает, действительны до возврата соответствующей ABI-функции.

Вызовы, обращающиеся к одному объекту `MMA_Server` (create/register/start/local_port/get_handle/stop/destroy), должны внешним образом сериализоваться вызывающим приложением. Не останавливай и не уничтожай сервер из одного из его callbacks. Callback может запросить cancellation, но отдельный поток приложения должен вызвать stop/destroy, чтобы присоединиться к runtime.

Операции `MMA_ServerHandle` могут выполняться конкурентно, пока handle остаётся действительным. Уничтожение handle не должно одновременно происходить с отправкой или обновлением конфигурации через этот же handle.

### Завершение обработки запроса

Route callback должен создать stack-owned `MMA_ResponseInfo` и вызвать:

```c
int32_t status = mma_request_complete(token, &response);
```

Request ID берётся из активного completion token и не является полем `MMA_ResponseInfo`. Сервер сам задаёт версию ответа. Укажи желаемый статус в `response.opcode`, а при необходимости заполни `route`, `route_len`, `payload`, `payload_len`, `options` и `options_count`.

Нельзя сохранять request или token для асинхронного завершения. Если приложению нужна длительная операция, скопируй необходимые данные и передай их в собственный executor; сам C route callback всё равно должен завершить запрос синхронно до возврата.

### C ServerHandle

Получай handle только после успешного `mma_server_start()`:

```c
MMA_ServerHandle *handle = NULL;
if (mma_server_get_handle(server, &handle) != MMA_OK) {
    /* Ошибка получения handle. */
}
```

Отправка в channel:

```c
MMA_ResponseInfo message = {0};
message.opcode = MMA_RESPONSE_CHANNEL_MESSAGE;
message.route = (const uint8_t *)"notification";
message.route_len = (uint8_t)strlen("notification");
message.payload = payload;
message.payload_len = (uint32_t)payload_len;

int32_t status = mma_server_handle_send_to_channel(
    handle, connection_id, request_id, &message
);
```

C API выполняет неблокирующую отправку. Заполненная исходящая очередь, неизвестный connection ID или частично неудачный broadcast возвращаются как `MMA_SERVER_ERROR`. ID `0` означает broadcast зарегистрированным channel-соединениям.

Для изменения конфигурации во время работы создай полную `MMA_ServerConfig`, сохрани все неизменяемые стартовые значения и вызови `mma_server_handle_change_config()`. Текущий сервер принимает изменения конфигурации Framer и request timeout; стартовые ресурсы и лимиты через этот API не меняются.

### Коды возврата C ABI

| Код | Константа | Значение |
|---:|---|---|
| `0` | `MMA_OK` | Успешное выполнение |
| `-1` | `MMA_INVALID_ARGUMENT` | Некорректный указатель или аргумент |
| `-2` | `MMA_INVALID_CONFIG` | Конфигурация отклонена |
| `-3` | `MMA_SERVER_ERROR` | Ошибка операции сервера |
| `-4` | `MMA_SERVER_ALREADY_STARTED` | Операция недопустима после запуска или сервер уже запущен |
| `-5` | `MMA_REQUEST_ALREADY_COMPLETED` | Активный запрос уже был завершён |
| `-6` | `MMA_REQUEST_CANCELLED` | Запрос отменён или превысил timeout |
| `-7` | `MMA_CALLBACK_CONTEXT` | Операция требует внешнего контекста, а не callback-потока |

Точные правила callback и владения памятью определены в `include/mma.h`. При интеграции на C или C++ используй заголовок вместе с этим руководством.

## Go bindings

Go-пакет расположен в [`go/`](go/). Его import path — `github.com/Edestuss0/MMA/go`, имя пакета — `cabi`. Руководство доступно на [английском](go/README.md) и [русском](go/README.ru.md).

Для динамической загрузки Rust native library используется `purego`. CGO не требуется. Перед привязкой остальных символов пакет проверяет, что библиотека сообщает ABI 4.

Начинай с `cabi.DefaultServerConfig()`, а не с нулевого `ServerConfig`. Default helper запрашивает значения через native C ABI, поэтому библиотека должна быть доступна загрузчику.

## Ограничения и эксплуатационные замечания

- `max_connections` и `max_in_flight` — semaphores, создаваемые при запуске; текущая реализация не меняет их размер во время работы.
- `max_batch` и `write_timeout` фиксируются при создании writer каждого соединения и не обновляются динамически.
- `address` и TLS-настройки определяют создание listener/acceptor и требуют перезапуска для изменения.
- Исходящая channel-очередь ограничена. `send_to_channel` может ждать освобождения места; `try_send_to_channel` может отклонить отправку. Асинхронный broadcast выполняется последовательно и может задерживаться медленным получателем.
- Текущий пользовательский disconnect hook связан с явным запросом channel-disconnect; транспортный EOF/cleanup удаляет channel, но не гарантирует вызов пользовательского hook во всех сценариях.
- Синхронные Rust/C/Go handlers не должны выполнять блокирующий I/O или длительные CPU-операции на Tokio workers. Для блокирующей работы используй собственный ограниченный executor.
- Текущая C callback-модель синхронная и ограничена временем callback. Она не поддерживает сохранение completion token для последующего завершения.
- TLS проверяет только серверную сторону; текущий Rust TLS builder не настраивает аутентификацию клиента по сертификату.
- У логирования есть ограничения реализации, описанные в разделе [Логирование](#логирование). До исправления удержания WorkerGuard и runtime watcher не считай runtime-перенастройку логирования или гарантированный non-blocking flush поддерживаемыми.

## Тесты и CI

Workflow репозитория выполняет:

```bash
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo build --locked --release --lib
cargo build --locked --release --examples
go test ./go
go vet ./go
```

Также workflow компилирует оба C-примера с native library, проверяет совместимость заголовка с C++17, запускает Go native integration tests в Linux и Windows и пакует native-релизы для четырёх OS/architecture targets.

Чтобы запустить Go native integration tests с локально собранной библиотекой:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test -tags native_integration ./go
```

В Windows PowerShell:

```powershell
cargo build --locked --release --lib
$env:MMA_NATIVE_DIR = (Resolve-Path .\target\release).Path
go test -tags native_integration ./go
```

## Версионирование

В репозитории используются независимые версии:

| Версия | Текущее значение | Назначение |
|---|---:|---|
| Rust package | `0.3.0` | Версия Cargo package |
| Native C ABI | `4` | `MMA_ABI_VERSION` / `mma_abi_version()` |
| Go module | `github.com/Edestuss0/MMA` | Go-модуль, содержащий подкаталог `go` |

Версия C ABI не совпадает с версией Cargo package. Native library и её C/Go bindings должны использовать одну ABI-версию. Go loader отклоняет native library, если `mma_abi_version()` не совпадает с версией, которую ожидают bindings.

История изменений: [CHANGELOG.md](CHANGELOG.md) и [CHANGELOG.ru.md](CHANGELOG.ru.md).

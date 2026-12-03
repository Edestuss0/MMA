# Changelog

[English](CHANGELOG.md) · **Русский**

Здесь фиксируются значимые изменения MMA. Формат — [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/). Версии следуют [Semantic Versioning](https://semver.org/lang/ru/); до `1.0.0` breaking API change повышает minor-версию.

Метки совместимости:

| Метка | Поверхность | Значение |
|---|---|---|
| **Wire** | `MMA_VERSION` и семантика frame | Байты и семантика, общие для участников соединения |
| **Rust** | публичный API Rust crate | Публичные Rust-типы и функции |
| **ABI** | `libMMA` и `include/mma.h` | Native-символы, layout, callbacks и владение памятью |
| **Go** | `github.com/Edestuss0/MMA/go` | Публичный Go API и контракт Go/native |
| **CI** | сборка и release workflow | Тесты, native-пакеты и публикация GitHub Release |

## [0.2.1] - [0.3.0]

### Добавлено

- **Единый native request descriptor.** Добавлены `MMA_OptionInfo`, единый `MMA_RequestInfo` и `MMA_ResponseInfo`. Route-, channel- и lifecycle-callback используют одно представление запроса; отдельного legacy request-объекта и типа `Fast` больше нет. *ABI*
- **Запрос версии ABI во время выполнения.** Добавлены `MMA_ABI_VERSION` и `mma_abi_version()`. Текущая ABI сообщает версию `3`; Go loader проверяет её до связывания остальных native-символов. *ABI / Go*
- **Callback-scoped completion route.** Добавлен opaque `MMA_CompletionToken` и `mma_request_complete(token, response)`. Route callback синхронно передаёт ответ до возврата. *ABI*
- **Единый Go `RequestInfo`.** Go-пакет предоставляет один тип запроса с `Route`, `Payload []byte` и `Options`; `Clone()` создаёт собственные данные для использования после callback. *Go*
- **Оптимизации Go ResponseBuilder.** Добавлены переиспользуемое callback-хранилище, inline-хранилище payload и option descriptors, переиспользуемый overflow и проверка identity pointer для ECHO payload. *Go / производительность*
- **Асинхронные Go channel helpers.** Добавлены async-регистрации channel/lifecycle handlers, которые клонируют данные запроса перед запуском callback в goroutine. *Go*
- **Набор тестов протокола.** Добавлены отдельные тесты кодирования/декодирования Framer в `tests/protocol/`; `rand` добавлен как dev-dependency для тестов. *Rust / tests*

### Изменено

- **C ABI 2 → ABI 3 — breaking change.** Удалены retained-request API `MMA_Request`, `mma_request_retain/release`, getters, opaque `MMA_Response`, функции создания/изменения response и completion после возврата callback. Вместо них используются borrowed request/response descriptors и callback-scoped completion token. *ABI*
- **Единое семейство callbacks вместо разделённого API.** Удалены старые Fast/V2 exports и legacy callback registration paths. Теперь есть один `MMA_RouteCallback`, один `MMA_ChannelCallback` и один request descriptor. *ABI*
- **Контракт borrowed memory.** Поля request descriptor и все достижимые из него указатели действительны только до возврата callback. `MMA_CompletionToken` действителен только в route callback и потоке, который его получил. Его нельзя удерживать или использовать асинхронно. *ABI / Go*
- **Синхронное завершение route.** Route callback обязан ровно один раз вызвать `mma_request_complete()` до возврата. Долгую работу нельзя продолжить, сохранив token. Channel/lifecycle callbacks остаются уведомлениями и не возвращают route-response. *ABI / поведение*
- **Владение response и сокращение копирований.** Буферы ответа копируются во время completion, кроме случая, когда указатель и длина payload полностью совпадают с исходным payload запроса; тогда Rust разделяет исходную аллокацию `Bytes`. *ABI / производительность*
- **Модель callback в Go.** Синхронные route/channel callbacks выполняются непосредственно на worker-потоках Tokio и должны быть короткими и неблокирующими. Для сохранения данных нужно вызвать `RequestInfo.Clone()`. Async channel/lifecycle helpers сначала клонируют запрос, затем создают goroutine на каждый callback; это не bounded worker pool. *Go / поведение*
- **Go native loader.** Теперь требуется ABI 3; loader сначала разрешает `mma_abi_version` и отклоняет несовместимые библиотеки до связывания остальных символов. Loader умеет скачивать/кешировать versioned native release и проверяет SHA-256; `MMA_NATIVE_DIR` выбирает локальную библиотеку. *Go*
- **Конфигурация.** Добавлены `write_timeout` и `socket_backoff`; validation отклоняет нулевые timeout и socket backoff больше одной секунды. `FramerConfig` отклоняет нулевой `max_message_length`. *Rust / C ABI / Go*
- **Rust defaults.** `Config::default().max_connections` изменён с `128_000` на `1_024`. Defaults C ABI остаются независимыми: `max_connections=128_000`, `max_batch=16`, `max_in_flight=1_024`. *Rust / ABI*
- **Ограничения динамического изменения конфигурации.** Во время работы теперь запрещено менять bind address, connection/in-flight limits, batch size, drain/shutdown/write timeouts, socket backoff и TLS. Framing config и request timeout по-прежнему можно менять динамически. *Rust / ABI / Go*
- **Регистрация каналов.** Channel ID `0` зарезервирован для broadcast и не может регистрироваться как ID соединения. Повторная регистрация ID отклоняется, а не перезаписывает существующий sender. *Rust / поведение*
- **Поиск route.** Ключи router теперь хранятся как `Bytes`, а не как выделяемые `String`. *Rust / производительность*
- **Структура network-кода.** Логика per-connection state/lifecycle вынесена в `network/context.rs`, обработка состояний запросов — в `network/handling.rs`, writer/status helpers — в `network/utils.rs`. *Rust / внутреннее изменение*
- **Кодирование Framer.** Encoder резервирует предполагаемую ёмкость буфера, увеличивает область заголовка перед записью полей и использует кешированную конфигурацию; тесты encode/decode расширены. *Rust / производительность и тесты*
- **CI/release workflow.** Добавлены Go tests и vet, native Go integration tests на Linux/Windows, проверка C++-совместимости заголовка и сборка native-пакетов для четырёх платформ с SHA-256. *CI*

### Исправлено

- Переходы состояния одного соединения обрабатываются отдельным connection context и сериализуются, что не позволяет двум конкурентным запросам одновременно принять решение из состояния Fresh. *Rust / поведение*
- Регистрация канала откатывается, если настройка channel-connect или его hook завершается ошибкой/panic. *Rust / поведение*
- Channel queues снимаются с регистрации при закрытии соединения; дублирующиеся channel IDs больше не перезаписывают существующий канал. *Rust / поведение*
- Response writer использует заданный `write_timeout`; ошибки accept используют заданный socket backoff. *Rust / поведение*
- Panic route/channel handlers локализуются обработкой запросов и, где применимо, преобразуются в поведение InternalError. *Rust / поведение*

### Миграция

- Пересоберите все C/C++ приложения с ABI 3 `include/mma.h` и связывайте их с соответствующей native library. Не смешивайте ABI 2 header/library с ABI 3 bindings.
- Замените `MMA_Request *` и `mma_request_get_info`/`retain`/`release` на callback-scoped `const MMA_RequestInfo *`.
- Замените создание `MMA_Response *` (`mma_response_new`, setters, destroy) на stack-owned `MMA_ResponseInfo`, передаваемый в `mma_request_complete`.
- Убедитесь, что каждый route callback вызывает `mma_request_complete` до возврата. Не сохраняйте и не передавайте `MMA_CompletionToken` в другой поток.
- В Go используйте `RequestInfo`; вызывайте `Clone()` перед сохранением данных или передачей в goroutine. Не используйте ABI 2 native binaries с текущим Go-пакетом.
- Оставляйте `MMA_VERSION` равной `1`, если меняется только native ABI: это версия wire-протокола, а не FFI-контракта.


## [0.2.1] - 2026-11-14

### Добавлено

- **Непрозрачный handle запроса и явное управление временем жизни.** `MMA_Request` стал opaque handle; добавлены `mma_request_retain` / `mma_request_release`, позволяющие сохранить запрос после возврата callback. Добавлены `mma_request_get_info`, индексный доступ к options (`mma_request_option_count`, `mma_request_option_at`) и `mma_request_is_cancelled`. *ABI*
- **Явное асинхронное завершение route.** Теперь route-callback получает `MMA_Request *` и возвращает `void`; C создаёт response через `mma_response_new`, setters и `mma_request_complete`. Завершить запрос можно после возврата callback, предварительно удержав его через `retain`. Добавлены коды `MMA_REQUEST_ALREADY_COMPLETED` и `MMA_REQUEST_CANCELLED`. *ABI*
- **Непрозрачный response.** `MMA_Response` теперь является opaque-объектом, памятью которого управляет библиотека; setters payload/options копируют входные буферы. Для `mma_request_complete` документировано владение response при успехе, повторном завершении и отмене. *ABI*
- **Обновлённые C-примеры.** Оба примера используют opaque handle, завершение route, channel/lifecycle notifications, `MMA_ServerHandle` и корректное завершение сервера. TLS-пример задаёт `tls_handshake_timeout` в миллисекундах. *ABI / examples*
- Добавлен `.gitattributes` с нормализацией текстовых файлов к LF, чтобы диффы оставались стабильными между Windows и Unix. *Репозиторий / tooling*

### Изменено

- **C ABI — несовместимая переработка.** `MMA_Request` и `MMA_Response` больше не являются публичными структурами, передаваемыми по значению. Удалены/заменены старые `MMA_Option`, `MMA_ChannelHandlerCallback`, callback с возвратом `MMA_Response`, alias `mma_server_route` и имя `MMA_RESPONSE_MESSAGE`. Новые callback-и возвращают `void`; channel/lifecycle callback-и получают `MMA_Request *`, `connection_id` и изменяемый `user_data`. Все C/C++ приложения необходимо пересобрать с актуальным `include/mma.h`. *ABI*
- **Модель выполнения C-callback.** Callback вызывается синхронно из Tokio runtime task; он не переносится в `spawn_blocking`. Блокирующий C-callback занимает worker Tokio и не может быть принудительно прерван через `request_timeout`. Для блокирующего I/O и CPU-задач приложение должно удержать запрос и передать работу в собственный ограниченный executor. *ABI / поведение*
- **Channel-callback-и являются уведомлениями.** Они не формируют route-response. `mma_request_complete` для channel/lifecycle запроса возвращает `MMA_INVALID_ARGUMENT`; владение response остаётся у вызывающей стороны. *ABI*
- **Владение запросом и response.** Каждый успешный `retain` должен иметь ровно один `release`. Указатели из request info и option API заимствованы и действительны только пока существует ссылка на запрос. Для корректного route-запроса completion забирает response при `MMA_OK`, `MMA_REQUEST_ALREADY_COMPLETED` и `MMA_REQUEST_CANCELLED`; при `MMA_INVALID_ARGUMENT` response остаётся у вызывающей стороны. *ABI*
- **Options.** Повторяющиеся ключи теперь разрешены encoder и decoder. Пустые key/value, усечённые записи, несовпадение числа options и лишние байты по-прежнему считаются ошибкой. Если приложению нужна уникальность ключей, оно должно проверять её самостоятельно. *Wire (проверка decoder)*
- **Framer encoder.** Теперь резервирует оценённую ёмкость кадра и явно увеличивает логическую длину буфера до размера header перед записью его полей. Framer также начинает работу с кешированной копией текущей конфигурации. *Внутренние изменения / производительность и корректность*
- **Workflow.** CI компилирует C-примеры на Linux и Windows/MSVC, а также проверяет C++-совместимость заголовка, используя opaque pointers вместо попытки создавать объекты непрозрачных типов. Пакеты native release по-прежнему собираются для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64. *Только CI/release*

### Исправлено

- В TLS-примере `tls_handshake_timeout` исправлен на миллисекунды (`10000` = 10 секунд).
- C-примеры игнорируют `SIGPIPE` на POSIX до начала обслуживания соединений: закрытие peer во время записи больше не завершает процесс примера.
- Удалён неиспользуемый импорт `AHashSet` из Framer.
- Исправлен комментарий в реализации C API, который ранее неверно описывал поток выполнения callback: вызов выполняется синхронно на worker Tokio.

### Миграция

- Пересоберите каждый C/C++-потребитель с новым `include/mma.h` и свяжите его с соответствующей версией `libMMA`. Не смешивайте заголовок из предыдущего snapshot с текущей динамической библиотекой.
- Вместо прямого доступа к полям request используйте `mma_request_get_info` и `mma_request_option_count` / `mma_request_option_at`.
- Замените route-callback-и, возвращавшие `MMA_Response`, на `void` callback-и с вызовом `mma_request_complete`.
- Перед передачей request в другой поток или executor вызовите `mma_request_retain`; каждый успешный `retain` должен иметь ровно один `release`.
- `mma_server_get_handle` можно вызывать только после успешного `mma_server_start`. Освобождайте handle до уничтожения сервера.


## [0.1.4] - 2026-11-07

### Изменено

- **Модель доставки в каналы — Rust, ABI (поведение).** Общий `tokio::sync::broadcast` (1024 сообщения, фильтрация по `conn_id` в каждом соединении) заменён на `ChannelHub`: таблицу из одной очереди `mpsc` на каждое channel-соединение, по **256 сообщений**.
  - Сообщение для одного `conn_id` идёт только в это соединение (поиск по хеш-таблице), а не будит все channel-соединения.
  - Сообщения больше не теряются через `Lagged`. При полной очереди отправитель ждёт (`send_to_channel`) или получает ошибку (`try_send_to_channel`, C ABI).
  - Неизвестный `conn_id` теперь ошибка (`"No such channel"`). Рассылка при отсутствии channel-соединений теперь `Ok` (раньше `Err`).
  - **Компромисс:** `send_to_channel(0, ..)` ждёт каждое соединение по очереди. Один клиент, который не читает, останавливает рассылку для всех остальных. Замер на loopback с `examples/main_server`: один молчащий клиент, сообщения по 64 КиБ — второй клиент получил 1322 из 3000 и дальше ничего, включая более позднее маленькое сообщение.
- **Rust API (breaking).**
  - `ServerHandle::send_to_channel` теперь `async fn(&self, id: u32, item: Response) -> Result<(), String>` (раньше синхронная, `Result<(), ()>`). Вызывающий код должен делать `.await`.
  - Новый `ServerHandle::try_send_to_channel(&self, id, item) -> Result<(), String>` без ожидания. При `id = 0` пробует все каналы и при частичном сбое возвращает `Partial broadcast: N/M channels accepted the message`.
  - Удалён `core::commands::ChannelSendedMessage`.
  - Новый публичный `core::server::ChannelHub` (`register`, `disconnect`, `send`, `try_send`).
- **C ABI (поведение, сигнатуры не менялись).** `mma_server_handle_send_to_channel` теперь использует путь без ожидания. Возвращает `MMA_SERVER_ERROR` для неизвестного `conn_id`, полной очереди (256) или частично принятой рассылки. Код, считавший `MMA_OK` признаком «подписчик существует», нужно пересмотреть.
- **Лимит запросов на соединение убран.** Семафор на 256 разрешений на соединение стал семафором на одно разрешение, которое упорядочивает решения о состоянии соединения. Единственный предел запросов в полёте — `max_in_flight` на весь сервер, так что одно соединение может занять его целиком.
- `ChannelConnect` с неверным route: payload `BadRequest` теперь `"Route must match the opcode"` (было `"Route must be doesn't match by opcode"`). *Wire (только текст)*
- `examples/main_server.rs` делает `await` у `send_to_channel`.

### Исправлено

- **`ChannelConnect` больше не создаёт канал до проверки route** (известная проблема 1 из 0.1.3). Неверный route ничего не оставляет.
- **`CHANNEL_DISCONNECT` больше не получает ответ `NotFound`** (известная проблема 2 из 0.1.3). После хука канал снимается с регистрации, соединение закрывается без ответа; кадр в channel-обработчики не попадает.
- **Закрытое соединение снимает свой канал с регистрации** при EOF, ошибке чтения, остановке сервера и после `CHANNEL_DISCONNECT`. (Пользовательский disconnect-hook при обрыве соединения по-прежнему не вызывается; см. ниже.)
- **Гонка состояния на новом соединении.** Решение о состоянии для каждого кадра принимается под семафором на одно разрешение, поэтому два кадра больше не могут оба пройти как `Fresh` (например, `Once` и `ChannelConnect`, или два `ChannelConnect`). Найдено чтением кода; автотеста на гонку нет.
- **Panic в хуках локализуется.** Panic в connect-хуке откатывает регистрацию канала и даёт `InternalError`; panic в disconnect-хуке даёт `InternalError`.
- Внутренняя ошибка регистрации при connect даёт `InternalError` вместо наполовину открытого канала.
- Убран отладочный `println!("connect, N")` при каждом подключении к каналу.

## [0.1.3] - 2026-11-02

### Добавлено

- **Хуки жизненного цикла соединения** — пользовательский код при открытии канала и при его закрытии клиентом. *Rust, ABI*
  - Rust: `Router::register_on_channel_connect_handler(f)` и `Router::register_on_channel_disconnect_handler(f)`, где `f: Fn(Request, u32) -> impl Future<Output = ()>`. Повторный вызов заменяет хук. Методы вызова `Router::on_channel_connect` / `on_channel_disconnect` публичные.
  - C: `mma_server_register_on_channel_connect_handler` и `mma_server_register_on_channel_disconnect_handler` (сигнатура как у `mma_server_register_channel_handler`, без route). Добавлены в `mma.h` и экспортируются `libMMA`; эти две функции — единственные добавления ABI.
- **Зарезервированные routes** `CHANNEL_CONNECT` и `CHANNEL_DISCONNECT`. `router::ReservedRoutes` стал `pub`, получил вариант `CHANNEL_DISCONNECT` и реализует `Display`. *Rust, Wire*
- `Request` реализует `Clone`. *Rust*
- `examples/main_server.rs` показывает оба hook-а (они рассылают `Connect: …` / `Disconnect: …` сообщения всем каналам).
- `mma_gui_client.py`: тестовый клиент на Tkinter, только стандартная библиотека Python. Принимает полную раскладку (`FramerConfig`), отправляет все три opcode запроса, декодирует ответы, имеет самотест кодека.
- README (`README.md`, `README.ru.md`): §5.5 (зарезервированные routes и hooks), примеры hooks для Rust и C, новые C-функции, обновлённые правила потоков и структура репозитория. `CHANGELOG.md` и `CHANGELOG.ru.md`.
- GitHub Actions workflow `.github/workflows/native-release.yml`: на каждый push запускает `cargo test`, собирает release-библиотеки, компилирует C-пример с `-Werror` и проверяет, что `mma.h` компилируется как C++. На тегах `v*` собирает native-пакеты для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64 (библиотека + `mma.h`, на Windows также import library MSVC, с SHA-256-файлами) и публикует GitHub Release. Первая версия workflow компилировала `native-bridge/bridge.c`, которого нет в `master`; последующие коммиты убрали этот шаг.

### Изменено

- **Wire — семантика запросов (не раскладка кадра):**
  - Запрос `ChannelConnect` обязан нести route `CHANNEL_CONNECT` (без учёта регистра). Любой другой route даёт `BadRequest` с payload `"Route must be doesn't match by opcode"`, соединение остаётся `Fresh`. Клиенты, отправлявшие произвольный route, должны обновиться.
  - `ChannelMessage` с route `CHANNEL_DISCONNECT` в состоянии `Channel` запускает disconnect hook и затем закрывает соединение (после завершения in-flight работы). В состоянии `Fresh` возвращается `BadRequest` (`"Channel not connected"`).
  - `MMA_VERSION` **не** повышена. Изменение семантики зарезервированных routes оставлено внутри wire version `1` и задокументировано в README.
- **ABI — модель выполнения callbacks (поведение, не сигнатуры):** C-callbacks (routes, channel handlers, hooks) теперь выполняются в blocking pool Tokio, а не на async worker threads. Одновременно работает не более `min(max_in_flight, 128)`; остальные ждут слот, ожидание входит в `request_timeout`. Callback, переживший `request_timeout`, продолжает держать слот, а `mma_server_stop` ждёт работающие callbacks, поэтому остановка может превысить `shutdown_grace`. Callbacks, рассчитывавшие на конкретный поток или прежнюю параллельность, нужно перепроверить. *ABI*
- **ABI — аргументы callbacks:** `MMA_Request` для channel callbacks и hooks строится из самого запроса (с его реальным route); для обычных routes содержимое не меняется. Значение, отличное от `MMA_OK`, из channel callback или hook пишется в stderr; клиенту оно не отправляется. *ABI*
- **ABI — проверки аргументов:** `valid_slice` теперь отклоняет длины больше `isize::MAX`; ошибка инициализации router печатается в stderr до возврата `MMA_SERVER_ERROR` из `mma_server_start`. *ABI*
- Внутренние (private) изменения `src/network/network.rs`: у per-connection loop появился cancellation token `disconnect`, `handle_cmd` принимает дополнительный disconnect closure, connect closure возвращает channel ID. Публичные элементы не изменились. Route callback теперь переносит response в blocking task; это также устраняет утечку response, если request future отброшена до запуска задачи (вывод по чтению кода, не измерение).
- Форматирование и комментарии `// SAFETY:` в `src/c_api.rs`; удалён неиспользуемый импорт `Ipv4Addr`.

### Исправлено

- Синхронный C callback больше не блокирует async worker Tokio (см. *Изменено → ABI*). Это устраняет главный риск starvation, указанный в прежнем README («callbacks выполняются на worker-потоках»).

[0.2.1]: https://github.com/Edestuss0/MMA/compare/v0.1.4...v0.2.1
[0.3.0]: https://github.com/Edestuss0/MMA/compare/v0.2.1...v0.3.0
[0.1.4]: https://github.com/Edestuss0/MMA/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/Edestuss0/MMA/compare/432905c...v0.1.3

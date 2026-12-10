# История изменений

[English](CHANGELOG.md) · **Русский**

Здесь фиксируются значимые изменения MMA. Структура документа основана на [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Версии следуют [Semantic Versioning](https://semver.org/); до `1.0.0` breaking changes публичного API отражаются в minor-версии.

В проекте есть несколько независимых поверхностей совместимости:

| Поверхность | Значение |
|---|---|
| **Rust** | Публичный Rust API crate |
| **ABI** | Native symbols, layout C-структур, callbacks и правила владения памятью |
| **Go** | Публичный API `github.com/Edestuss0/MMA/go` и контракт Go/native |
| **CI** | Сборка, тесты и публикация native-артефактов |

Запись `0.3.0` описывает состояние текущего репозитория и остаётся **Unreleased**, пока не создан release tag.

## [0.3.0] - Unreleased

### Добавлено

- **Конфигурация native logging.** В конфигурацию native-сервера добавлена `MMA_LoggingConfig`; соответствующие настройки доступны через Rust и Go config types: флаг включения, уровень, отображение target, ANSI-форматирование, ёмкость очереди и поведение при её переполнении. *Rust / ABI / Go*
- **Проверка версии C ABI.** Публичный заголовок определяет `MMA_ABI_VERSION 4`, а native library экспортирует `mma_abi_version()`. Go loader проверяет версию ABI до привязки остальных native symbols. *ABI / Go*
- **Загрузчик native-библиотеки для Go.** Добавлена загрузка через `purego`, выбор локальной библиотеки через `MMA_NATIVE_DIR`, выбор версии через `MMA_NATIVE_VERSION`, принудительное обновление через `MMA_NATIVE_REFRESH`, версионированный cache и проверка SHA-256 скачанных release-артефактов. *Go*
- **Единая Go-модель запроса.** Добавлен `RequestInfo` с route, payload и options, а также `Clone()` для получения данных, которыми владеет приложение. Добавлен переиспользуемый API `ResponseBuilder` с inline payload и option descriptors. *Go*
- **Асинхронные Go helpers для channel/lifecycle.** Добавлены обёртки регистрации асинхронных обработчиков channel-сообщений и hooks подключения/отключения. Обёртки клонируют callback-scoped данные запроса и создают отдельную Go goroutine для каждого callback. *Go*
- **Native integration coverage.** Добавлены Go native integration tests, линковка C-примеров, проверка заголовка через C++17 и multi-platform release packaging с checksum-файлами. *CI*

### Изменено

- **Контракт C callbacks.** Текущий ABI использует callback-scoped descriptors `MMA_RequestInfo` и `MMA_ResponseInfo`. Route callbacks получают opaque `MMA_CompletionToken` и обязаны ровно один раз вызвать `mma_request_complete()` до возврата. Указатели запроса и token нельзя сохранять после callback. *ABI*
- **Требования к выполнению callbacks.** C callbacks и синхронные Go handlers выполняются на Tokio runtime workers. Они должны быть короткими и неблокирующими: блокирующий foreign code занимает runtime worker. *ABI / Go*
- **Доставка channel-сообщений.** Для активных channel-соединений используются ограниченные очереди на каждое соединение. ID `0` зарезервирован для broadcast; ненулевые ID адресуют одно соединение. Асинхронный Rust broadcast выполняется последовательно и может задерживаться медленным получателем; неблокирующий handle path может сообщать о частичной ошибке рассылки. *Rust / ABI / Go*
- **Контракт динамической конфигурации.** `ServerHandle::change_config` и `ServerHandle.ChangeConfig` отклоняют изменения ресурсов и лимитов, создаваемых при старте. Текущая runtime-реализация применяет `frame_config` и `request_timeout`; адрес listener, semaphores, параметры writer и TLS требуют перезапуска. Настройки логирования пока не связаны с runtime watcher. *Rust / ABI / Go*
- **Различающиеся defaults.** Rust `Config::default()` использует `max_batch = 255` и `max_connections = 1_024`. C ABI defaults (они же используются Go `DefaultServerConfig()`) задают `max_batch = 16` и `max_connections = 128_000`; в обоих случаях `max_in_flight = 1_024`. *Rust / ABI / Go*
- **Доступ Framer к конфигурации.** Per-connection Framer использует атомарно публикуемый неизменяемый снимок конфигурации и локальный cache, а Tokio `watch` распространяет обновления на активные соединения. *Rust / производительность*
- **Модель владения callback-данными Go.** Данные запроса в синхронном callback являются borrowed и действительны только до его возврата. Перед сохранением или передачей в асинхронную работу приложение должно вызвать `RequestInfo.Clone()`. Async channel/lifecycle helpers выполняют клонирование до dispatch. *Go*
- **Цели native release.** Release workflow собирает артефакты для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64. *CI*

### Исправлено

- Имена route и channel handlers проверяются на дубликаты между обеими коллекциями при создании router.
- При повторном использовании Go response builder borrowed route очищается до возврата builder в pool.
- Go native config conversion передаёт descriptor конфигурации логирования.
- Native server проверяет конфигурацию до запуска и применяет настроенный writer timeout и backoff после ошибки accept.
- ID channel-соединений выделяются без перехода через зарезервированный нулевой ID.

### Известные ограничения

- `Server::run_until` сейчас вызывает глобальную инициализацию логгера, но не сохраняет возвращённый `LoggingRuntime`. Поэтому содержащийся в нём `WorkerGuard` уничтожается сразу после вызова. Также нет runtime watcher, связанного с `watch::Receiver<Config>`. До исправления не полагайся на корректный жизненный цикл non-blocking writer или runtime-изменение уровня логирования в production.
- `tracing` устанавливает process-global Subscriber. Повторная инициализация или запуск нескольких серверов в одном процессе может привести к ошибке; владение Subscriber следует перенести на уровень инициализации приложения/процесса.
- `change_config` распространяет последнее значение `Config` через `watch`; это не барьер для опустошения старых ответов и не механизм согласования переключения конфигурации на клиенте.
- Пользовательский channel-disconnect hook связан с явным запросом отключения. При транспортном EOF channel удаляется, но текущая реализация не гарантирует вызов пользовательского hook для каждого транспортного сбоя.
- `send_to_channel(0, ...)` выполняет последовательный асинхронный broadcast. Заполненная очередь одного получателя может задержать отправку следующим.

### Заметки по миграции

- Пересобери C и C++ приложения с `include/mma.h` из ABI 4. Не смешивай заголовок ABI 4 с native library другой версии.
- Перед использованием native symbols сравни `mma_abi_version()` и `MMA_ABI_VERSION`. Go loader делает эту проверку автоматически.
- Используй `MMA_RequestInfo` в route, channel и lifecycle callbacks. Данные запроса являются borrowed и ограничены временем callback.
- Route callback должен ровно один раз вызвать `mma_request_complete()` до возврата. Не сохраняй `MMA_CompletionToken` и не передавай его другому потоку.
- Вызывай `RequestInfo.Clone()` перед сохранением Go request data или передачей в goroutine.
- Начинай с `DefaultServerConfig()` в Go и `mma_server_config_default()` в C. Rust defaults и C/Go defaults намеренно различаются.
- Считай параметры, обозначенные как startup-only, неизменяемыми после создания сервера. Через `ServerHandle` меняй только те поля, для которых прямо заявлена runtime-поддержка.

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
- **Options.** Повторяющиеся ключи теперь разрешены encoder и decoder. Пустые key/value, усечённые записи, несовпадение числа options и лишние байты по-прежнему считаются ошибкой. Если приложению нужна уникальность ключей, оно должно проверять её самостоятельно. *Rust*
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
- `ChannelConnect` с неверным route: payload `BadRequest` теперь `"Route must match the opcode"` (было `"Route must be doesn't match by opcode"`). *Поведение Rust API*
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
- **Зарезервированные routes** `CHANNEL_CONNECT` и `CHANNEL_DISCONNECT`. `router::ReservedRoutes` стал `pub`, получил вариант `CHANNEL_DISCONNECT` и реализует `Display`. *Rust API*
- `Request` реализует `Clone`. *Rust*
- `examples/main_server.rs` показывает оба hook-а (они рассылают `Connect: …` / `Disconnect: …` сообщения всем каналам).
- `mma_gui_client.py`: тестовый клиент на Tkinter, только стандартная библиотека Python. Принимает полную раскладку (`FramerConfig`), отправляет все три opcode запроса, декодирует ответы, имеет самотест кодека.
- README (`README.md`, `README.ru.md`): §5.5 (зарезервированные routes и hooks), примеры hooks для Rust и C, новые C-функции, обновлённые правила потоков и структура репозитория. `CHANGELOG.md` и `CHANGELOG.ru.md`.
- GitHub Actions workflow `.github/workflows/native-release.yml`: на каждый push запускает `cargo test`, собирает release-библиотеки, компилирует C-пример с `-Werror` и проверяет, что `mma.h` компилируется как C++. На тегах `v*` собирает native-пакеты для Windows x86-64, Linux x86-64, macOS x86-64 и macOS arm64 (библиотека + `mma.h`, на Windows также import library MSVC, с SHA-256-файлами) и публикует GitHub Release. Первая версия workflow компилировала `native-bridge/bridge.c`, которого нет в `master`; последующие коммиты убрали этот шаг.

### Изменено

- **Поведение зарезервированных routes:**
  - Запрос `ChannelConnect` должен использовать зарезервированный route `CHANNEL_CONNECT` (без учёта регистра). Любой другой route получает `BadRequest` с payload `"Route must match the opcode"`, соединение остаётся в состоянии `Fresh`.
  - `ChannelMessage` с route `CHANNEL_DISCONNECT` в состоянии `Channel` запускает disconnect hook и затем закрывает соединение после завершения in-flight работы. В состоянии `Fresh` возвращается `BadRequest` (`"Channel not connected"`).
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

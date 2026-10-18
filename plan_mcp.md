# План: поддержка MCP в Fast Video Cataloger (plan_mcp.md)

> Первый шаг исполнителя: сохранить этот документ как `plan_mcp.md` в корне репозитория (CRLF) и внести
> раздел MCP в `CLAUDE.md` (текст — в шаге 12). Документ рассчитан на исполнение более простой моделью: шаги атомарны,
> у каждого есть «Готово, когда…». Не пропускать шаги, не менять порядок, не добавлять функции сверх плана.

## Context

Нужно, чтобы внешний агент (Claude Desktop / Claude Code / любой MCP-клиент) мог работать с каталогом:
искать и читать видео, править метаданные, теги, актёров, каст, жанры, сцены, запускать индексацию,
а при запущенном GUI — выбирать и проигрывать видео. Это **системное архитектурное решение**: каждый новый
пользовательский функционал в дальнейшем обязан получать MCP-tool (или явную пометку «UI-only»).
Параллельно: тесты покрывают мало функционала — для MCP нужен тест на каждый tool и добивка покрытия ядра.

Принятые решения (согласовано с пользователем):
- **Оба режима транспорта** над одним слоем tools:
  1. `fvc --mcp <catalog.fvc>` — stdio, без окна, пароль из env `FVC_PASSWORD`.
  2. `fvc [catalog.fvc] --mcp-port <N>` — Streamable HTTP на `127.0.0.1:N/mcp` внутри работающего GUI.
- **Охват**: данные + индексация; в GUI-режиме дополнительно select / play / stop.
- **Протокол**: свой JSON-RPC 2.0 на `serde_json`, без SDK (`rmcp` не использовать), без tokio.
- **Тесты**: тест успеха + тест ошибки на каждый tool, плюс недостающие тесты db / indexer / maintenance / crypt / UI.

## Ограничения проекта (обязательно соблюдать)

- CRLF во всех файлах проекта, новые файлы тоже CRLF. После правки проверить, что окончания строк не поменялись.
- Не коммитить, не делать `git add`. Сборку/тесты запускает пользователь (если он не попросил иначе).
- Не писать в **stdout** ничего, кроме JSON-RPC, в коде, достижимом из `--mcp` (никаких `println!`; логи — `eprintln!`).
- БД трогать только из потока, который владеет `Db` (`rusqlite::Connection` не `Sync`). HTTP-поток к `Db` не прикасается.
- Ошибки — `anyhow::Result`, никаких `unwrap()`/`panic!` на пользовательских данных.
- Стиль кода как в окружающем коде: короткие doc-комментарии `///`, без лишних абстракций.

## Архитектура

```
             ┌──────────── src/mcp/protocol.rs ────────────┐
stdin/stdout │ handle(&mut dyn Backend, &Value) -> Option<Value>
 (stdio.rs) ─┤   initialize / ping / tools/list / tools/call│
             └───────────────┬─────────────────────────────┘
HTTP thread                  │ tools.rs: TOOLS (таблица name/описание/schema/run)
 (http.rs) ── channel ──► App::poll_mcp() в App::frame()      │
                             ▼                                 ▼
                    trait Backend { db(), after_mutation(), index_*, select/play/stop }
                       ├── impl for App      (src/app/mcp_backend.rs, GUI)
                       └── impl for Headless (src/mcp/headless.rs, stdio)
```

- **Один слой tools** (`tools.rs`) работает только через `trait Backend` → одинаковое поведение в обоих режимах.
- Tools вызывают существующие функции `Db` (`src/db.rs`), `maintenance::check`, `indexer::*`. Логика Act-обработчиков
  не дублируется в UI: UI-обработчики остаются как есть, tools — параллельный вход в те же функции `Db`.
- **Блокировка каталога**: GUI и headless держат эксклюзивный `File::try_lock()` (Rust ≥ 1.89, есть 1.90) на
  `<catalog>.fvc.lock`, иначе два процесса перезапишут файл друг друга.

## Новые зависимости (`Cargo.toml`, секция `[dependencies]`)

```toml
serde_json = "1"
base64 = "0.22"
tiny_http = "0.12"
```

## Файлы

| Файл | Что |
|---|---|
| `src/lock.rs` (новый) | `pub fn lock(catalog: &Path) -> Result<File>` |
| `src/mcp/mod.rs` (новый) | `trait Backend`, `IndexStatus`, `gui_only()`, `pub mod ...` |
| `src/mcp/protocol.rs` (новый) | JSON-RPC диспетчер |
| `src/mcp/tools.rs` (новый) | таблица `TOOLS`, хелперы аргументов, JSON-представления |
| `src/mcp/headless.rs` (новый) | `struct Headless` + `impl Backend` |
| `src/mcp/stdio.rs` (новый) | `serve(...)`, `run(path)` |
| `src/mcp/http.rs` (новый) | `start(...)`, `struct Request`, `struct HttpServer` |
| `src/mcp/tests.rs` (новый) | тесты протокола и всех tools |
| `src/app/mcp_backend.rs` (новый) | `impl mcp::Backend for App` |
| `src/main.rs` | разбор аргументов `--mcp`, `--mcp-port`; `mod lock; mod mcp;` |
| `src/app.rs` | поля `mcp_rx`, `mcp_server`, `lock`; `start_mcp`, `poll_mcp`; вынести `spawn_job`, `portrait_jpeg`; статус-бар |
| `docs/mcp.md` (новый) | как подключить, список tools, карта Act ↔ tool |
| `CLAUDE.md`, `process.md` | правила поддержки MCP, Done/TODO |

---

## Шаг 1. Блокировка каталога — `src/lock.rs`

```rust
//! Exclusive lock of an open catalog: `<catalog>.fvc.lock` next to it, held while the catalog is open,
//! so the GUI and `fvc --mcp` never write the same file at once.

use anyhow::{anyhow, Result};
use std::fs::File;
use std::path::Path;

pub fn lock(catalog: &Path) -> Result<File> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(catalog.with_extension("fvc.lock"))?;
    f.try_lock().map_err(|_| anyhow!("Catalog is open in another Fast Video Cataloger process"))?;
    Ok(f)
}
```
- Lock-файл не удалять (безвредно, удаление при занятом lock на Windows не работает).
- GUI (`src/app.rs`): поле `lock: Option<std::fs::File>`. В `set_catalog` **в самом начале**:
  если `self.catalog.as_ref().map(|c| &c.0) != Some(&path)` → `let l = crate::lock::lock(&path)?;`, после успешной
  смены каталога `self.lock = Some(l)`. Тот же путь → lock не трогать. Проверить, что UI-тесты, переоткрывающие
  каталог в одном `App`, не падают.
- Тесты в `src/lock.rs`: `second_lock_fails_until_first_dropped` (lock → второй lock Err с текстом выше → drop → lock Ok).

Готово, когда: `cargo test --release lock` зелёный, все существующие UI-тесты зелёные.

## Шаг 2. Каркас `src/mcp/mod.rs`

```rust
//! MCP (Model Context Protocol) server: the catalog's functions as MCP tools.
//! Transports: stdio (`fvc --mcp <catalog>`, no window) and HTTP inside the GUI (`--mcp-port`).
//! Keep in sync with the UI: every user-facing function needs a tool (see docs/mcp.md).

pub mod headless;
pub mod http;
pub mod protocol;
pub mod stdio;
pub mod tools;
#[cfg(test)]
mod tests;

use crate::db::Db;
use crate::indexer::Job;
use anyhow::{anyhow, Result};
use std::path::PathBuf;

/// Indexing progress reported by `index_status`.
#[derive(Default, Clone)]
pub struct IndexStatus {
    pub running: bool,
    /// "2/5  c:\videos\a.mp4"
    pub current: String,
    /// 0..1 over files.
    pub progress: f32,
    /// Last lines of the indexing log (max 50).
    pub log: Vec<String>,
}

/// What a tool may use. GUI (`App`) and headless (`Headless`) implement it.
pub trait Backend {
    /// Err("No catalog open") when there is none.
    fn db(&self) -> Result<&Db>;
    fn catalog_path(&self) -> Option<PathBuf>;
    /// Called after every tool that changed the catalog. GUI: reload lists/caches. Headless: save the file.
    fn after_mutation(&mut self) -> Result<()>;
    fn save(&mut self) -> Result<()>;
    fn index_start(&mut self, job: Job) -> Result<()>;
    fn index_status(&mut self) -> IndexStatus;
    /// true = a running job was told to stop.
    fn index_cancel(&mut self) -> bool;
    fn select_video(&mut self, _id: i64) -> Result<()> { Err(gui_only()) }
    fn play_video(&mut self, _id: i64, _time: f64) -> Result<()> { Err(gui_only()) }
    fn stop_player(&mut self) -> Result<()> { Err(gui_only()) }
}

pub fn gui_only() -> anyhow::Error {
    anyhow!("This tool needs the running GUI (start fvc with --mcp-port)")
}
```

## Шаг 3. Протокол — `src/mcp/protocol.rs`

Спецификация: MCP `2025-06-18`, JSON-RPC 2.0, без batch.

```rust
pub const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Response to one JSON-RPC message, None for notifications (no "id").
pub fn handle(b: &mut dyn Backend, msg: &Value) -> Option<Value>
```
Алгоритм `handle`:
1. Если `msg` не объект или `msg["jsonrpc"] != "2.0"` → `error(id_or_null, -32600, "Invalid Request")`.
2. `id = msg.get("id")`; `method = msg["method"].as_str()`; нет `method` → -32600.
3. Если `id` отсутствует → это notification: ничего не делать (в т.ч. `notifications/initialized`,
   `notifications/cancelled`) и вернуть `None`.
4. `match method`:
   - `"initialize"`: версия = `params.protocolVersion`, если она в `VERSIONS`, иначе `VERSIONS[0]`. Результат:
     ```json
     {"protocolVersion": "<v>", "capabilities": {"tools": {"listChanged": false}},
      "serverInfo": {"name": "fast-video-cataloger", "version": env!("CARGO_PKG_VERSION")},
      "instructions": "Video catalog. Use list_videos to find videos, get_video for details ..."}
     ```
   - `"ping"` → `{}`.
   - `"tools/list"` → `{"tools": tools::list()}` (без пагинации).
   - `"tools/call"`: `name = params.name` (нет → -32602 "Missing tool name"); `args = params.arguments` или `{}`;
     tool не найден → -32602 `"Unknown tool: <name>"`. Иначе `tools::call(b, name, &args)`:
     `Ok(result)` → `result`; `Err(e)` → `{"content":[{"type":"text","text": e.to_string()}], "isError": true}`
     (ошибки исполнения — это результат с `isError`, а не JSON-RPC error — так требует спека).
   - иное → -32601 `"Method not found: <m>"`.
5. Ответ: `{"jsonrpc":"2.0","id":id,"result":...}` или `{"jsonrpc":"2.0","id":id,"error":{"code":c,"message":m}}`.

Хелпер `pub fn error(id: Value, code: i64, message: &str) -> Value` — публичный (нужен stdio/http для -32700).

## Шаг 4. Tools — `src/mcp/tools.rs`

### 4.1 Структура (таблица = и реестр, и диспетчер, рассинхрон невозможен)

```rust
pub enum Out {
    Json(Value),
    /// JPEG bytes + JSON text shown next to the image.
    Image(Vec<u8>, Value),
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema of the arguments (always {"type":"object", ...}).
    pub schema: fn() -> Value,
    /// Changes the catalog: `Backend::after_mutation` runs after success.
    pub mutates: bool,
    /// Deletes data (MCP annotation destructiveHint).
    pub destructive: bool,
    pub run: fn(&mut dyn Backend, &Value) -> Result<Out>,
}

pub static TOOLS: &[Tool] = &[ /* все tools из 4.3, в порядке таблицы */ ];

pub fn find(name: &str) -> Option<&'static Tool>
pub fn list() -> Vec<Value>   // [{name, description, inputSchema, annotations:{readOnlyHint: !mutates, destructiveHint}}]
pub fn call(b: &mut dyn Backend, name: &str, args: &Value) -> Result<Value>
```
`call`: `find` → `(t.run)(b, args)?` → если `t.mutates` → `b.after_mutation()?` → превратить `Out` в результат:
- `Json(v)` → `{"content":[{"type":"text","text": serde_json::to_string_pretty(&v)}], "structuredContent": v}`
  (`structuredContent` только если `v` — объект; массив обернуть: `{"items": v}`).
- `Image(jpeg, v)` → `{"content":[{"type":"image","data": base64(jpeg),"mimeType":"image/jpeg"},{"type":"text","text": v}]}`.
  base64: `base64::engine::general_purpose::STANDARD.encode(..)`.

Каждый `run` — отдельная функция `fn t_<name>(b: &mut dyn Backend, a: &Value) -> Result<Out>`; schema —
`fn s_<name>() -> Value { json!({...}) }`. Для tools без аргументов — общий `fn s_none()` → `{"type":"object","properties":{}}`.

### 4.2 Хелперы аргументов (в `tools.rs`)

```rust
fn req_i64(a: &Value, k: &str) -> Result<i64>      // "Missing or invalid argument '<k>' (integer)"
fn opt_i64(a: &Value, k: &str) -> Result<Option<i64>>  // есть, но не integer → Err
fn req_str(a: &Value, k: &str) -> Result<String>   // trim; пустая → Err "Argument '<k>' must not be empty"
fn opt_str(a: &Value, k: &str) -> Result<Option<String>>
fn opt_bool(a: &Value, k: &str) -> Result<Option<bool>>
fn opt_f64(a: &Value, k: &str) -> Result<Option<f64>>
fn i64_list(a: &Value, k: &str) -> Result<Vec<i64>>  // нет → пусто
fn str_list(a: &Value, k: &str) -> Result<Vec<String>>
fn video_or_err(db: &Db, id: i64) -> Result<Video>   // "Video <id> not found"
fn actor_or_err(db: &Db, id: i64) -> Result<Actor>   // ищет в db.actors(): "Actor <id> not found"
fn tag_by_name(db: &Db, name: &str) -> Result<Tag>   // all_tags, eq_ignore_ascii_case: "Keyword '<n>' not found"
fn rating_arg(v: i64) -> Result<i64>                 // 0..=5, иначе "Rating must be 0..5"
fn gender_arg(s: &str) -> Result<Gender>             // "not_set"|"male"|"female"
```

JSON-представления:
- `fn video_json(db, &Video) -> Value`: `{id, title, path, length_seconds, length: crate::app::fmt_time(..), description,
  rating, genre_id, genre (имя или null), link, added: index_time, file_size, views, last_viewed}`.
- `fn actor_json(&Actor) -> Value`: `{id, first, last, name: a.name(), gender: "not_set"|"male"|"female", bio, link, videos}`.
- `fn tag_json(&Tag) -> Value`: `{id, name}`.

### 4.3 Список tools

Обозначения: **M** = `mutates`, **D** = `destructive`, **G** = только GUI (через методы `Backend`).

| tool | аргументы (обяз. **жирным**) | реализация | Act / UI-аналог |
|---|---|---|---|
| `catalog_info` | — | `catalog_path`, `db.totals()`, кол-во genres/actors/all_tags, `index_status().running` | статус-бар |
| `list_videos` | text, title, description, link, path, keyword, actor, genre_id, rating, rating_cmp(`below_or_equal`/`equal`/`above_or_equal`), tag_ids[], tags_all, actor_ids[], sort(`id`/`title`/`length`/`path`/`rating`/`added`/`size`/`link`/`views`), desc, limit(=100, ≤1000), offset(=0) | собрать `db::Filter`; `text` заполняет title/path/description/link/keyword/actor (как Quick Search со всеми полями, `apply_quick_search` app.rs:2270); `db.list_videos(&f)`; срез offset/limit → `{total, videos:[video_json]}` | Filter Videos, Quick Search, сортировка, FilterByActor |
| `get_video` | **id** | `video_or_err` + `video_tags` + `cast` + `thumbs` (без image) + `scene_tags_for_video` → `{...video_json, keywords:[name], cast:[actor_json], scenes:[{id,time,time_text,keywords}]}` | Video Details / Keywording / Cast / Scenes |
| `get_video_cover` | **id** | `db.video_cover(id)` → `Image`; нет → Err "Video <id> has no cover" | превью |
| `get_scene_image` | **scene_id** | `db.thumb_image` → `Image`; нет → Err "Scene <id> not found" | SaveSceneAs |
| `list_keywords` | — | `all_tags` | Keywording suggestions |
| `list_genres` | — | `genres` | Genre combo |
| `list_actors` | name | `actors`, фильтр по `name()` contains (без регистра) | Actors pane |
| `get_actor` | **id** | `actor_or_err` + `list_videos(actor_ids=[id])` → `{...actor_json, videos:[{id,title}]}` (поле `videos` перезаписать списком, число — в `video_count`) | Edit Actor |
| `get_actor_portrait` | **id** | `actor_image` → `Image`; нет → Err "Actor <id> has no portrait" | портрет |
| `update_video` **M** | **id**, title, description, link, genre_id (0 = не задан), rating | `video_or_err`, применить только переданные поля, `genre_id` проверить по `genres()` ("Genre <id> not found"), `rating_arg`; `db.update_video` → video_json | SaveVideo |
| `remove_video` **M D** | **id** | `video_or_err`; `db.delete_video` → `{removed:id, note:"file kept on disk"}`. GUI: если играет это видео — `after_mutation` закроет плеер | RemoveVideo |
| `add_video_keyword` **M** | **video_id**, **name** | `video_or_err`; `add_video_tag` | AddTag (Video) |
| `remove_video_keyword` **M** | **video_id**, **name** | `tag_by_name`; `remove_video_tag` | RemoveTag (Video) |
| `add_scene_keyword` **M** | **scene_ids**[], **name** | пустой список → Err; `add_thumb_tag` для каждой | AddTag (Scenes) |
| `remove_scene_keyword` **M** | **scene_ids**[], **name** | `tag_by_name`; `remove_thumb_tag` | RemoveTag (Scenes) |
| `add_scene` **M** | **video_id**, **time** (сек ≥ 0, ≤ length) | `indexer::grab_frame(path, t, THUMB_WIDTH)`, `jpeg_size`, `insert_thumb` → `{scene_id, time}`; файла нет → Err "File not found: …" | Capture |
| `delete_scenes` **M D** | **scene_ids**[] | `delete_thumb` для каждой | DeleteScenes |
| `set_cover_from_scene` **M** | **video_id**, **scene_id** | `set_cover_from_thumb` | CoverFromScene |
| `create_actor` **M** | **first**, last, bio, link, gender, portrait_scene_id, portrait_file, cast_video_id | `insert_actor` + `update_actor` + портрет (см. ниже) + `add_cast` → actor_json | NewActor / NewCastActor / NewActorFromScene / SaveActorDlg |
| `update_actor` **M** | **id**, first, last, bio, link, gender, portrait_scene_id, portrait_file | частичное обновление, `update_actor`, портрет | EditActor / SaveActorDlg / PickPortrait / DropPortrait |
| `delete_actor` **M D** | **id** | `delete_actor` | DeleteActor |
| `add_cast` **M** | **video_id**, **actor_id** | оба проверить; `add_cast` | AddCast |
| `remove_cast` **M** | **video_id**, **actor_id** | `remove_cast` | RemoveCast |
| `create_genre` **M** | **name** | `genre_id(name)` → `{id,name}` | AddGenre |
| `rename_genre` **M** | **id**, **name** | проверить id; `rename_genre` | RenameGenre |
| `delete_genre` **M D** | **id** | проверить id; `delete_genre` | DeleteGenre |
| `add_default_genres` **M** | — | `add_default_genres` → `{added:n}` | DefaultGenres |
| `check_catalog` **M** | — | `maintenance::check(db)` → `{missing:[{id,title,path}], duplicates:[[{id,title,path,file_size,length_seconds}]], sizes_updated}` (M — обновляет FileSize) | CheckCatalog |
| `index_files` **M** | **paths**[], recursive(=true), interval(сек, по умолчанию Settings `ThumbInterval` или 60), keywords[], genre (имя), rating | каталоги → `indexer::collect(p, recursive)`, файлы → `indexer::is_video`; несуществующий путь → Err "Path not found: …"; убрать уже каталогизированные (`video_id_by_path`); пусто → Err "No new video files"; `b.index_start(Job{..})` → `{queued, already_cataloged}` | Add Videos + StartJob |
| `index_status` | — | `b.index_status()` → `{running,current,progress,log}` | прогресс Add Videos |
| `index_cancel` | — | `b.index_cancel()` → `{cancelled: bool}` | Cancel |
| `save_catalog` | — | `b.save()` → `{saved: path}` | Ctrl+S |
| `select_video` **G** | **id** | `video_or_err`; `b.select_video(id)` | Select |
| `play_video` **G** | **id**, time(=0) | `b.play_video(id, t)` | Play |
| `stop_player` **G** | — | `b.stop_player()` | Stop |

Портрет (`create_actor`/`update_actor`): ровно один из `portrait_scene_id` (байты `thumb_image`) или `portrait_file`
(путь к jpg/png); оба → Err "Use portrait_scene_id or portrait_file, not both". Байты → `image::load_from_memory` /
`image::open` → `crate::app::portrait_jpeg(img)` (шаг 7) → `set_actor_image`.

`index_files`, `index_status`, `index_cancel`, `save_catalog` — **не** `mutates` (сохранение/обновление делает Backend сам).

Описания tools: одно-два предложения на английском, формулировки как в UI оригинала (напр. для `remove_video`:
"Remove the video from the catalog. The file is kept on disk."). Описание аргументов — в schema `"description"`.

## Шаг 5. Headless backend — `src/mcp/headless.rs`

```rust
pub struct Headless {
    db: Db,
    /// None = tests without a file (save is a no-op).
    file: Option<(PathBuf, crypt::Key, std::fs::File /* lock */)>,
    job: Option<Running>,
    log: Vec<String>,
}
struct Running { rx: Receiver<Msg>, cancel: Arc<AtomicBool>, current: String, progress: f32 }

impl Headless {
    /// Opens an encrypted catalog. Plain SQLite catalogs: Err("Catalog is not password protected; open it in the GUI once").
    pub fn open(path: &Path, password: &str) -> Result<Headless>   // lock::lock → fs::read → crypt::decrypt → Db::load_memory
    pub fn from_db(db: Db) -> Headless                              // для тестов
    fn poll(&mut self)                       // drain rx как App::poll_job (app.rs:829); на Finished: job=None, save()
    /// Stdin closed: stop indexing (finished videos stay), wait for Finished, save.
    pub fn shutdown(&mut self) -> Result<()>
}
```
`impl Backend for Headless`:
- `db()` → `Ok(&self.db)`; `catalog_path()` → путь из `file`.
- `after_mutation()` → `if self.job.is_none() { self.save() } else { Ok(()) }` (во время индексации сохранит `poll` на Finished).
- `save()` — как `App::save_catalog` (app.rs:491): `crypt::encrypt(key, &db.image()?)`, запись в `.fvc.tmp`, `rename`.
- `index_start(job)` → занято → Err "Indexing is already running"; `indexer::spawn(db.uri.clone(), job, cancel, tx, || {})`.
- `index_status()` → сначала `self.poll()`, затем данные; `log` — последние 50 строк.
- `index_cancel()` → `cancel.store(true)`.
- select/play/stop — дефолт трейта (gui_only).

## Шаг 6. stdio — `src/mcp/stdio.rs`

```rust
/// Newline-delimited JSON-RPC: one message per line in, one response per line out.
pub fn serve(b: &mut dyn Backend, input: impl BufRead, mut output: impl Write) -> Result<()>
/// `fvc --mcp <catalog>`: password from FVC_PASSWORD.
pub fn run(path: &Path) -> Result<()>
```
- `serve`: для каждой непустой строки: `serde_json::from_str` → ошибка → `protocol::error(Value::Null, -32700, "Parse error")`;
  иначе `protocol::handle`. `Some(resp)` → `writeln!(output, "{}", resp)` + `flush()`. Пустые строки пропускать.
- `run`: `FVC_PASSWORD` нет → Err "Set FVC_PASSWORD to the catalog password"; `Headless::open`;
  `serve(&mut h, stdin().lock(), stdout().lock())`; затем `h.shutdown()`.
- Release-сборка имеет `windows_subsystem = "windows"`: stdio через пайпы родителя работает; проверить вручную (шаг «Проверка»).

## Шаг 7. Изменения в `src/app.rs` (минимальные)

1. Вынести из `set_portrait` (app.rs:1136) свободную функцию и использовать её там же:
   ```rust
   /// Actor portrait as stored in the catalog: fits 320x400, JPEG.
   pub fn portrait_jpeg(img: image::DynamicImage) -> Result<Vec<u8>>
   ```
2. Вынести из `start_job` (app.rs:811) запуск: `fn spawn_job(&mut self, job: Job)` — всё от `self.log.push("Indexing …")`
   до `self.job = Some(..)` кроме `self.queue.clear()`. `start_job` собирает `Job` и вызывает `spawn_job`.
3. Поля `App`: `mcp_rx: Option<Receiver<mcp::http::Request>>`, `mcp_server: Option<mcp::http::HttpServer>`,
   `lock: Option<std::fs::File>` (шаг 1). Инициализация `None` в `with_ctx`.
4. `pub fn start_mcp(&mut self, port: u16) -> Result<u16>`: канал; `mcp::http::start(port, std::env::var("FVC_MCP_TOKEN").ok(), tx, move || ctx.request_repaint())`;
   сохранить; вернуть фактический порт; `status = "MCP server on http://127.0.0.1:<port>/mcp"`.
5. `fn poll_mcp(&mut self)`: `while let Ok(req) = rx.try_recv() { let r = mcp::protocol::handle(self, &req.msg); let _ = req.reply.send(r); }`
   (rx временно взять через `self.mcp_rx.take()` и вернуть после цикла — иначе конфликт заимствований).
   Вызов в `frame()` сразу после `self.poll_job();` (app.rs:2797).
6. `App::new(cc, catalog, mcp_port: Option<u16>)`: после `with_ctx` — `if let Some(p) = mcp_port { let r = app.start_mcp(p); app.ok(r); }`.
7. `ui_status`: при `mcp_server.is_some()` справа текст `MCP :<port>` (стиль как соседние элементы статус-бара).
8. `mod mcp_backend;` рядом с `mod ui_tests;` (app.rs:3306).

## Шаг 8. GUI backend — `src/app/mcp_backend.rs`

`impl crate::mcp::Backend for App` (дочерний модуль — видит приватные поля):
- `db()` → `self.db.as_ref().ok_or_else(|| anyhow!("No catalog open"))`.
- `catalog_path()` → `self.catalog.as_ref().map(|c| c.0.clone())`.
- `after_mutation()` (сохраняет автосейв GUI, сам не пишет файл):
  1. `self.covers.clear(); self.portraits.clear();`
  2. если `player_video` больше нет в БД → `close_player()`;
  3. если `selected` больше нет в БД → `selected = None; edit = None; scenes.clear(); scene_sel.clear();`
     иначе `select(id)` заново (перечитывает edit/сцены/теги/каст);
  4. `reload_lists(); refresh_videos();` → `Ok(())`.
- `save()` → `self.save_catalog()`.
- `index_start(job)` → `self.job.is_some()` → Err "Indexing is already running"; иначе `self.spawn_job(job)`.
- `index_status()` → из `self.job` (`current`, `file_progress`) + последние 50 строк `self.log`.
- `index_cancel()` → `cancel.store(true)` если job есть.
- `select_video(id)` → `self.tab = Tab::Catalog; self.select(id)`; `play_video(id,t)` → `self.select(id); self.play(id,t)`;
  `stop_player()` → `self.close_player()`. Все — `Ok(())`.

## Шаг 9. HTTP — `src/mcp/http.rs` (tiny_http)

```rust
pub struct Request { pub msg: Value, pub reply: Sender<Option<Value>> }
pub struct HttpServer { pub port: u16, server: Arc<tiny_http::Server> }
impl Drop for HttpServer { fn drop(&mut self) { self.server.unblock(); } }
/// Listens on 127.0.0.1:port (0 = any free port).
pub fn start(port: u16, token: Option<String>, tx: Sender<Request>, wake: impl Fn() + Send + 'static) -> Result<HttpServer>
```
Поток `for mut rq in server.incoming_requests()`:
1. URL (без query) ≠ `/mcp` → 404.
2. Метод `GET` / `DELETE` → 405 (SSE-поток не поддерживаем — допустимо по спеке); не `POST` → 405.
3. Заголовок `Origin` есть и не начинается с `http://127.0.0.1`, `http://localhost` → 403 (защита от DNS rebinding — требование спеки).
4. `token` задан и `Authorization` ≠ `Bearer <token>` → 401.
5. Тело ≤ 16 MiB (иначе 413), JSON-парсинг → ошибка → 200 + `protocol::error(Null, -32700, "Parse error")`.
6. `tx.send(Request{..})`, `wake()`, `reply_rx.recv_timeout(120 s)`: таймаут → 503; `Some(v)` → 200
   `Content-Type: application/json`, тело `v`; `None` → 202 без тела.
Каждый запрос обрабатывать в том же потоке последовательно (GUI всё равно однопоточен).

## Шаг 10. `src/main.rs`

```
fvc [catalog.fvc] [--mcp-port <N>]   GUI (+ HTTP MCP server)
fvc --mcp <catalog.fvc>              stdio MCP server, no window
```
Разбор вручную по `std::env::args().skip(1)`. `--mcp`: `mcp::stdio::run(path)`, ошибка → `eprintln!` + `std::process::exit(1)`,
**до** `eframe::run_native`. Неверный порт → `eprintln!` и exit 2. Добавить `mod lock; mod mcp;`. `App::new(cc, catalog, port)`.

## Шаг 11. Тесты

### 11.1 MCP — `src/mcp/tests.rs`
Фикстура (по образцу `seed()` в `src/app/ui_tests.rs:195`): `fn seeded() -> (Headless, Seed)` — 2 видео
(Alpha: существующий temp-файл, 2 сцены, keyword "nature", сцена с "sunset", актёр John Doe с портретом и в касте;
Beta: отсутствующий файл), обёрнуто `Headless::from_db`. Хелперы:
```rust
fn rpc(b: &mut dyn Backend, method: &str, params: Value) -> Value      // id=1, возвращает весь ответ
fn call(b: &mut dyn Backend, tool: &str, args: Value) -> Value         // result; assert!(isError != true)
fn call_err(b: &mut dyn Backend, tool: &str, args: Value) -> String    // assert isError == true, вернуть текст
fn json_of(result: &Value) -> Value                                    // structuredContent
```
Обязательные тесты (имена фиксированы):
- Протокол: `initialize_negotiates_version` (известная версия → она же; неизвестная → `2025-06-18`; serverInfo/capabilities),
  `notification_has_no_response`, `ping`, `unknown_method_is_32601`, `invalid_request_is_32600`,
  `unknown_tool_is_32602`, `missing_tool_name_is_32602`, `tool_error_is_result_with_is_error`.
- Реестр: `tools_list_is_valid` — имена уникальны, snake_case, description непустой, `inputSchema.type == "object"`,
  каждый `required` есть в `properties`, `annotations.readOnlyHint == !mutates`, число = `TOOLS.len()`.
- Реестр: `every_tool_rejects_bad_arguments` — каждый tool с `required` вызвать с `{}` → `isError`, текст содержит имя аргумента.
- На **каждый** tool из 4.3 — `tool_<name>`: успешный вызов + проверка эффекта через `Db` + минимум один ошибочный
  (несуществующий id / пустое имя / неверный enum). Для **M**-tools в headless с файлом — один общий тест
  `mutation_saves_encrypted_file` (temp-каталог через `crypt::encrypt`, `Headless::open`, `update_video`,
  расшифровать файл — `decrypt_catalog` из ui_tests как образец — и увидеть новый title).
- Картинки: `get_video_cover`/`get_scene_image`/`get_actor_portrait` → `content[0].type == "image"`, base64 декодируется в JPEG (`FF D8`).
- GUI-only в headless: `gui_tools_fail_headless` (текст содержит "--mcp-port").
- `index_files_and_status` (нужен ffmpeg, как `indexer::tests::index_generated_clip` — взять оттуда генерацию клипа):
  `index_files` → опрашивать `index_status` до `running == false` (таймаут 60 с) → видео есть в `list_videos`;
  повтор → Err "No new video files".
- Headless: `open_wrong_password`, `open_plain_catalog_is_refused`, `second_open_is_locked`, `shutdown_saves`.
- stdio: `stdio_serves_lines` — `serve` на `Cursor` из 3 строк (initialize, notification, мусор) → в выводе ровно
  2 строки: ответ initialize и `-32700`.
- HTTP: `http_transport` — `start(0, Some("t"), tx, ||{})`, поток-обработчик с `Headless::from_db` отвечает на `Request`;
  клиент — сырой `std::net::TcpStream` (`POST /mcp HTTP/1.1`, `Content-Length`, `Connection: close`). Проверить:
  200 + result; notification → 202; `/x` → 404; GET → 405; `Origin: http://evil.com` → 403; без токена → 401.

### 11.2 GUI + MCP — в `src/app/ui_tests.rs`
- `mcp_changes_show_in_ui`: Harness с seed-каталогом (как в существующих тестах), вызвать
  `crate::mcp::protocol::handle(&mut h.app, &json!(..tools/call..))` для `update_video` (новый title) → `h.frame()` →
  `h.has("New title")`; `select_video` → `h.app.selected == Some(id)`; `remove_video` выбранного → selected `None`, строки нет;
  `add_cast`/`create_actor` → актёр в Actors pane.
- `mcp_http_in_gui`: `h.app.start_mcp(0)`; клиент в отдельном потоке шлёт `tools/call catalog_info`; главный поток крутит
  `h.frame()` до завершения клиента (≤ 5 с) → ответ содержит число видео.
- `catalog_lock_blocks_second_app`: второй `Harness` открывает тот же путь → статус/диалог с текстом из `lock.rs`.

### 11.3 Добивка ядра (существующие модули)
Перед началом: `cargo llvm-cov --release --summary-only` и `--html` — записать исходные цифры в `process.md`.
Добавить (в `#[cfg(test)] mod tests` соответствующего файла):
- `db.rs`: `delete_video_removes_scenes_tags_cast_views`, `delete_actor_removes_cast_and_image`,
  `delete_genre_clears_video_genre`, `rating_cmp_each_variant`, `tags_any_vs_all`, `sort_every_column_both_directions`,
  `scene_tags_add_remove`, `cover_from_thumb`, `totals_counts_sizes`, `settings_overwrite`.
- `indexer.rs`: `collect_recursive_and_flat` (temp-дерево), `is_video_case_insensitive`, `scene_times_edges`
  (длина 0, интервал > длины, дробные), `jpeg_size_of_garbage_is_zero`.
- `maintenance.rs`: `sizes_updated_counts_changed_files`.
- `crypt.rs`: `truncated_and_plain_data_rejected`.
Цель: `src/mcp/*` ≥ 90 % строк, общее покрытие не ниже исходного. Цифры «до/после» — в `process.md`.

## Шаг 12. Документация

- `docs/mcp.md` (новый, CRLF, английский): запуск обоих режимов; подключение:
  - Claude Code: `claude mcp add fvc --env FVC_PASSWORD=... -- C:\path\fvc.exe --mcp C:\cat\my.fvc`
    и `claude mcp add --transport http fvc http://127.0.0.1:7801/mcp` (+ `--header "Authorization: Bearer <token>"`).
  - Claude Desktop: `claude_desktop_config.json` → `{"mcpServers":{"fvc":{"command":"...fvc.exe","args":["--mcp","...my.fvc"],"env":{"FVC_PASSWORD":"..."}}}}`.
  - Таблица tools (из 4.3) + **карта Act ↔ tool** + список UI-only Act с причиной:
    `Refresh`, `Step`, `KeywordScene`, `SetCatalogView`, `AddVideoDialog`, `NewActor`/`NewCastActor`/`EditActor`
    (открывают диалоги; данные — через create/update_actor), `PickPortrait`/`PastePortrait`/`DropPortrait`
    (заменены `portrait_file`/`portrait_scene_id`), `SaveSceneAs` (→ `get_scene_image`), `OpenDefault`/`ShowInFolder`
    (открывают окна ОС — сознательно не выставлены), `Capture` (→ `add_scene`), `SaveVideo` (→ `update_video`).
  - Безопасность: HTTP только `127.0.0.1`, проверка Origin, `FVC_MCP_TOKEN`; tools читают локальные пути (`index_files`, `portrait_file`).
- `CLAUDE.md` — добавить раздел (английский, CRLF):

```markdown
## MCP server (system design decision — keep in sync)
- `src/mcp/` exposes the catalog as MCP tools: `fvc --mcp <catalog>` (stdio, password in `FVC_PASSWORD`) and
  `fvc --mcp-port <N>` (HTTP `127.0.0.1:N/mcp` inside the GUI). Docs + Act <-> tool map: `docs/mcp.md`. Plan: `plan_mcp.md`.
- Every change of user-facing functionality must keep MCP in sync, in the same change:
  - new `Act` variant / new data-changing UI action / new pub `Db` fn used by the UI -> add a tool in `src/mcp/tools.rs`
    (`TOOLS` table) or list it as UI-only with the reason in `docs/mcp.md`;
  - changed behaviour or validation of an `Act` handler -> change the matching tool the same way;
  - new tool -> `tool_<name>` test (success + error) in `src/mcp/tests.rs`; update the tool table in `docs/mcp.md`.
- Tools reach the app only through `trait mcp::Backend` (`App` in `src/app/mcp_backend.rs`, `Headless` in
  `src/mcp/headless.rs`). Never touch UI fields from `tools.rs`; GUI-only effects = new `Backend` method with a
  `gui_only()` default.
- Mutating tools set `mutates: true` (-> `Backend::after_mutation`: GUI reloads, headless saves). Deleting tools set `destructive: true`.
- Tool names and argument names are a public API: never rename/remove, only add optional arguments.
- Nothing may print to stdout on the `--mcp` path (stdout is the protocol); use `eprintln!`.
- The catalog is locked (`src/lock.rs`, `<catalog>.fvc.lock`) while open in either mode.
```
  Также обновить в CLAUDE.md: раздел Stack (`serde_json`, `base64`, `tiny_http`), Build/run (CLI-флаги, новое число тестов),
  Layout of the code (`src/mcp/*`, `src/lock.rs`, `src/app/mcp_backend.rs`).
- `process.md`: в Done — «MCP server (stdio + HTTP), N tools, lock, тесты, покрытие до/после»; в TODO убрать
  «Scripting/extension API» → заменить на «MCP: resources (обложки как resources), progress notifications, SSE».

## Порядок выполнения и критерии

1. `plan_mcp.md` + раздел CLAUDE.md → проверить CRLF.
2. Шаг 1 (lock) → тест lock + все старые тесты зелёные.
3. Шаги 2–4 (mod, protocol, tools без индексации и GUI-tools) + `Headless::from_db` → тесты 11.1 протокол/реестр/data-tools.
4. Шаг 5–6 (headless с файлом, stdio) → тесты headless/stdio, `mutation_saves_encrypted_file`.
5. Индексация (`index_*`) → `index_files_and_status`.
6. Шаги 7–9 (App, mcp_backend, HTTP) → тесты 11.2 и `http_transport`.
7. Шаг 10 (main) → ручная проверка ниже.
8. 11.3 добивка ядра → покрытие.
9. Шаг 12 документация, `process.md`.
После каждого пункта: `cargo build --release` без warnings, `cargo test --release` зелёный (запускает пользователь,
если не разрешил запуск исполнителю).

## Проверка (end-to-end)

1. `cargo test --release` — все тесты (старые 37 + новые) зелёные; `cargo llvm-cov --release --summary-only` — `src/mcp` ≥ 90 %.
2. stdio вручную (PowerShell):
   ```powershell
   $env:FVC_PASSWORD="pw"
   '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}',
   '{"jsonrpc":"2.0","method":"notifications/initialized"}',
   '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | .\target\release\fvc.exe --mcp C:\cat\test.fvc
   ```
   → две строки JSON, во второй список tools. Проверить именно release-сборку (windows_subsystem).
3. MCP Inspector: `npx @modelcontextprotocol/inspector .\target\release\fvc.exe --mcp C:\cat\test.fvc` — вызвать
   `list_videos`, `get_video_cover` (видна картинка), `update_video`; переоткрыть каталог в GUI — изменение на месте.
4. GUI + HTTP: `fvc.exe C:\cat\test.fvc --mcp-port 7801`, открыть каталог, `claude mcp add --transport http fvc http://127.0.0.1:7801/mcp`,
   попросить Claude: «выбери видео Alpha и запусти с 00:00:30» — видео выбирается и играет; «добавь keyword test» — появляется в Keywording.
5. Блокировка: при открытом GUI `fvc --mcp` того же каталога → ошибка «Catalog is open in another …», exit 1.

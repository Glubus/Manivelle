# Changelog

## 0.3.1

### Security

- `rquickjs` 0.15 replaces 0.14, whose QuickJS copy had use-after-free bugs a script could
  reach (RUSTSEC-2026-0709). Manivelle's own API does not change, but the `rquickjs` types
  re-exported in `manivelle::js` are those of 0.15: `Runtime::execute_pending_job` is gone,
  call `Ctx::drain_jobs`.

### Changed

- A script can no longer catch running out of memory: QuickJS now stops it there. The
  script that filled the memory is the one counted at fault, even inside a `try`.

## 0.3.0

### Security

- A package's modules, entry included, can no longer resolve outside the package directory,
  whatever `tsconfig.json` sits above it. A symlinked entry that leaves the package is
  refused. `load_project` is unchanged.
- Loading unrestricted code with `load_script` or `load_project` (and the `_in` variants)
  under the id of a package script fails with the new `EngineError::ScriptRestricted` until
  `unload_script` is called. It no longer lifts the script's permissions silently.
- A JavaScript array of more than 4 194 304 items, including a sparse `a.length = 2 ** 32 - 1`,
  fails to decode with a `CodecError` instead of building the items on the host.
- Typed decoding nested deeper than 128 levels fails with `value is nested too deeply or
  contains a cycle` instead of overflowing the stack.
- A permission such as `events*` is rejected in the manifest. `ns.*` is the only wildcard
  form; `*` alone still allows everything.

### Changed (breaking)

- Derived decoders read only own enumerable properties. An inherited field (prototype, class
  getter) no longer fills a field, and no inherited getter runs while decoding.
- `Engine::snapshot` and `serde_json::Value` leave out a property set to `undefined`, a
  function or a symbol. An array item of such a value becomes `null`, as with
  `JSON.stringify`; before, an `undefined` property became `null`. A `Date`, `Map`, `Set`
  or object with `toJSON` fails with `<Name> is not plain data` instead of becoming `{}`.
- `#[derive(TsSchema)]` refuses at compile time a field or variant that serde writes under
  one name and reads under another, on a type both encoded and decoded. Add
  `#[manivelle(encode_only)]` or `#[manivelle(decode_only)]`.
- One attribute declares every host function: `#[host_fn_with_ctx]` and `#[host_fn_async]`
  are removed, and `#[host_fn]` reads what the function needs from its parameters, a
  leading `ctx: &Caller<'_>` and a trailing `resolver: HostResolver<Output>`, each
  optional, around at most one input. Replace both attributes with `#[host_fn]`; the
  signatures stay as they are. An async function may now take no input (`fn(resolver)`).
- `#[host_fn]` requires `EngineError` as the error type.
- Every host function declared with the macro registers the same way, with
  `registry.function::<Marker>()`: the marker implements the new `RegisterHostFunction`
  trait, and `function` takes that trait, so hand-written `HostFunction` contracts register
  unchanged. The `Marker::register(&registry)` function generated for functions with a
  `Caller` or a resolver is removed: replace `FindUser::register(engine.registry())?` with
  `engine.registry().function::<FindUser>()?`. The marker is named after the function in
  `UpperCamelCase` (`find_user` becomes `FindUser`); a type of that name in the same module is a
  compile error.
- Running out of time or memory is no longer an `EngineError::Execution` to read: match on
  the new variants instead of the message.
  - `EngineError::Fault { script_id, what, fault, standing }` for a script that faults
    while an event, a timer or a host answer is delivered to it, and for a call over the
    script's memory quota. `fault` is a `ScriptFault` (`Budget`, `Memory`, `Quota`) and
    `standing` a `FaultStanding` (`Unlimited`, `Warned`, `Quarantined`). Its text is the
    message `Execution` carried before.
  - `EngineError::BudgetExceeded { timeout }` for a call, a load or the settling of an
    operation stopped at `execution_timeout`.
  - `EngineError::OutOfMemory` when the engine reaches `memory_limit_bytes`. The numbers
    its message used to carry are in `Engine::memory_stats()`.
- A value a script returns that does not convert to the requested Rust type (`call`,
  `call_typed`, `request`, and their deferred forms) fails with the new
  `EngineError::OutputDecoding { details }` instead of `EngineError::Execution`, so a
  script that threw and a script that returned the wrong shape are told apart by type.
  `details` is the path and the expectation (`position.x: expected number, got string`),
  without the `Error converting from js ...` prefix.

### Changed

- A host panic reaches a script as the same `InternalError` ("a host function panicked")
  from a host function or the `console` sink. The sink used to produce a `TypeError`.
- A thrown value that is not an `Error` (`throw { code: 1 }`) is reported as its JSON.
- `getrandom` is an optional dependency, enabled by the `cli` feature.
- The crate no longer builds oxc's minifier, mangler and declaration emitter: it runs the
  parse, transform and print steps itself instead of enabling oxc's `full` feature (6
  crates fewer). The JavaScript produced is the same.
- Contract validation reads the value where it is instead of copying it first: a string
  is checked without being copied, a declared field is read by its name, and a
  `Uint8Array` or `ArrayBuffer` passes a byte type without a look at each byte. With
  `ContractValidation::InputsAndOutputs`, in `cargo bench --bench native_bridge`:
  returning 1 MiB of `NativeBytes` went from 14.2 ms to about 33 µs, a call with a small
  untyped struct from about 2.6 µs to 1.4 µs, and a 1024-item array from about 62 µs to
  41 µs (the last three figures alternate the two builds over three rounds; the machine
  moved by up to 30 % between rounds). Calls with derived structs show no difference
  beyond that noise. `Schema::validate_json` no longer copies the JSON value either.
- What validation refuses, and where, changes in two cases. A value the schema leaves
  open (`unknown`, a `serde_json::Value`) is no longer walked by validation, so a cycle
  or a `Date` inside it is refused by decoding, with decoding's message. A symbol or a
  BigInt is reported as `expected <type>, got symbol` rather than `unsupported host
  bridge value`.
- `manivelle_bevy`: `with_engine` panics with the real `with_state` error, and the crate
  ships its `LICENSE`.

### Added

- `registry().api_schema()` describes every registered contract in one JSON document, in
  the manner of OpenAPI: `functions`, `events`, script `exports` and `contexts` by name,
  with the `///` comment as `description`, the `module` and `path` scripts import it from,
  and the types as JSON Schema 2020-12 under `schemas`, referenced with `$ref`. For
  documentation, API discovery and tools that do not read TypeScript.
- `Engine::pending_work()` counts the deferred results and async host calls still open,
  and `Engine::next_timer_due()` says how long until the earliest timer: a host loop that
  forgets `pump` or `advance_timers` can now be seen.
- `Engine::clear_faults(script_id)` forgets the faults counted against a script that is
  not quarantined; faults never expire on their own.
- `manivelle init` and `manivelle check --from` quote the last lines the program wrote to
  stderr when it fails to export its SDK, instead of asking to run it again by hand.
- `manivelle check --from <program>` fails when `manivelle/manivelle.d.ts` in a package is
  no longer what the program exports, and says to run `manivelle init` again: scripts are
  not type-checked against an API the program dropped.
- Examples `host_state` (`Engine::with_state`, `snapshot` and `restore`) and `packages`
  (`load_packages`, dependencies, a refused permission), both run in CI.
- `#[host_mod(namespace = "math", module = "app")]` makes every `#[host_fn]`
  and `#[host_event]` of the module importable: it sets
  `IMPORT_MODULE` and `EXPORT_PATH`, so a script, including one in a context group, writes
  `import { math } from "app"; math.add(..)`. `module` on `#[host_fn]` or `#[host_event]`
  directly is a compile error pointing to `#[host_mod]`.
- The generated declarations type import modules: every `IMPORT_MODULE` becomes a
  `declare module "..."` block (functions, nested objects, callbacks as handler-registering
  functions), so `import { math } from "app"` type-checks from `manivelle.d.ts` alone, with no SDK
  file or `paths` mapping; `manivelle init` projects get it with no extra setup.
- `examples/game_loop` loads its scripts from `examples/game_loop/*.ts`, typed by a checked-in
  generated `manivelle.d.ts`; it uses `#[host_mod]`, `#[host_fn]` and `#[host_event]`
  (including a typed `status` request), reloads the project from disk with `reload_changed`, fails
  when the checked-in declarations are stale, and `tsc` checks the scripts in the test suite.

### Fixed

- A protocol `Reply`, `Fatal` or `Packages` message is no longer dropped when the outbox is
  full; only console lines are. Dropping the link waits up to 2 s to flush.
- `request_deferred` finishes with the error when a handler returns a Promise the engine
  cannot watch, instead of staying open.
- A host answer whose Promise resolve fails rejects the script's Promise (`failed to deliver
  the host reply`) instead of leaving it pending.
- A panic while an async host reply is converted no longer strands the replies queued
  behind it.
- A script's own `Error('out of memory')` is no longer counted as a memory fault. A real one
  is recognised by its type.
- An engine at the maximum number of quota-tracked scripts returns an error from the load
  instead of panicking. A pathological allocation size is refused instead of wrapping.
- No event handler is entered after an interrupt requested before the first one.
- Registering a host function whose name has a reserved-word segment (`demo.function`) fails
  with `InvalidOptions` instead of producing an invalid `.d.ts`.
- A host contract that declares a type under a name already used with another shape, in the
  same or another contract, is refused at registration instead of being declared under the
  first shape.
- The generated SDK no longer exports a root named `ctx`, `events`, `call`, `models` or
  `manivelleSdk` twice.
- Registering a binding twice reports `DuplicateContract` instead of `InvalidOptions`.
- An optional contract field set to `undefined` passes validation. `Record<number, T>` keys
  validate as the canonical integers the decoder accepts, and `-0` is no integer key.
- Derived enums with a variant, tag or content named `__proto__` keep it as an own property.
- A map key with a lone surrogate fails with `expected Unicode text, got a string with lone
  surrogates`.
- The analysis recognises the generated SDK by its `.sdk.ts` name, not by a first-line marker.
- The transpile cache key includes the transpile options.
- `manivelle run` exits with the target's exit code and kills the child when waiting on it
  fails. `--no-packages --target` no longer hides a broken manifest. `check --fix` replaces
  the manifest atomically (symlinks are replaced, not followed) and handles non-ASCII
  manifests.
- On Windows, `manivelle run` could still report that the target exited before connecting
  when the target ended right after `Engine::setup_protocol`, for instance with
  `std::process::exit`: the connection is reset when the program ends, and the tool loses
  the greeting it had not read yet. The tool now answers the greeting with a `welcome` line
  (`FromTool::Welcome`) and `setup_protocol` returns only once it has it, so a target that
  returned has been heard. `setup_protocol` fails when the tool closes the connection
  without it or does not answer within 5 s, which also reports a wrong secret; a tool older
  than this one does not answer, so use the tool and the program of the same version.
- Docs: install instructions point to 0.2, Getting Started names `getting_started.ts`, and
  `manivelle_bevy` documents the derive feature.

## 0.2.1

### Added

- `Engine::with_state(&mut state, |engine| ...)` lends a `&mut` the host owns to the host
  functions that run inside the closure, and `Caller::with_state::<T, _>(|state| ...)` reads
  it from a handler registered with `function_with_caller`, `async_function_with_caller` or
  `#[host_fn_with_ctx]`. Any call that can enter a script (`call`, `emit`, `request`,
  `advance_timers`, `pump`, `load_script`, `reload_changed`) runs inside the scope unchanged,
  so a host reaches its game world, editor or database without a global or a `Mutex`.
  The state is taken back when the closure returns or panics.
- `EngineError::NoState` (a handler asked for the state outside a scope; a script can
  catch it), `EngineError::StateType { expected }` (the scope lent another type),
  `EngineError::StateBusy` (a handler up the call stack holds the state) and
  `EngineError::StateScopeActive` (`with_state` inside `with_state`: scopes do not nest).
- `Engine::snapshot()` runs the `ctx.hot.save` callback of every loaded script and returns a
  `StateSnapshot`: the saved states as plain data, serializable (it is a JSON object from
  script id to state, in id order). `Engine::restore(snapshot)` hands one back, before the
  scripts load: the first load of each script starts with its state as `ctx.hot.data`.
  A script with no `save`, or whose `save` returns `undefined`, is left out. `snapshot`
  refuses what JSON would lose (a function, a `Map`, a `Set`, a `Date`, a class instance, a
  cycle) and names the script and the place. `restore` fails with the new
  `EngineError::ScriptAlreadyLoaded { script_id }` for a script that is already loaded.

## 0.2.0

### Changed (breaking)

- `HostContractRegistry` is removed: its methods are inherent on `InMemoryHostContractRegistry`.
  The `register_*` names are gone (`register_function` → `function`, `register_function_with`
  → `function_with`, `register_function_with_caller` → `function_with_caller`,
  `register_async_function_with` → `async_function_with`,
  `register_async_function_with_caller` → `async_function_with_caller`, `register_callback`
  → `callback`, `register_request` → `request`, `register_context` → `context`).
- `InMemoryHostContractRegistry::descriptor(name)` is `get(name)`; `list()` is
  `descriptors()`; `typescript_declarations()` is `dts()` and `typescript_sdk()` is `sdk()`.
- `EngineError::ContractValidation::direction` is the new `Direction` enum
  (`Direction::Input` / `Direction::Output`, displayed as before) instead of `&str`.
- A host contract name registered twice fails with the new `EngineError::DuplicateContract
  { name }` instead of `EngineError::InvalidOptions`.
- `ScriptId` is a newtype (`pub struct ScriptId`) instead of `type ScriptId = String`. It
  shares its text on clone and derefs to `str`; it implements `Display`, `AsRef<str>`,
  `Borrow<str>`, `PartialEq<str>`, `From<&str>` and `From<String>`, and `as_str()` returns
  the text. Build one with `ScriptId::from(name)` and compare it with `== "name"`.
- `EngineError::ScriptNotFound::script_id` and `EngineError::FunctionNotFound::script_id`
  are `ScriptId` instead of `String`.
- `Emission<'a>` is `Emission`: it has no lifetime, and `failures` is
  `Vec<(ScriptId, EngineError)>` instead of `Vec<(&str, EngineError)>`, so it owns the ids.
- `ReloadReport::reloaded`, `ReloadReport::failed` and `ReloadReport::dispose_failed` hold
  `ScriptId` instead of `String`.
- `Engine::request` returns `Vec<(ScriptId, R)>` instead of `Vec<(&str, R)>`, and
  `Engine::request_deferred` returns `PendingCall<Vec<(ScriptId, R)>>` instead of
  `PendingCall<Vec<(String, R)>>`.
- `JsEncode::encode_js`, `JsDecode::decode_js` and `JsArgs::encode_args` return
  `Result<_, CodecError>` instead of `rquickjs::Result`. `CodecError` holds the path to the
  failing value as data (`path: Vec<PathSegment>`, where `PathSegment` is `Field`, `Index` or
  `Key`) and the cause. Its `Display` output is unchanged; `CodecError::at` adds a segment,
  and `From` converts it into `rquickjs::Error` at the QuickJS boundary.
- `Schema.name` is `Option<String>`: `None` is an anonymous shape rendered inline, replacing
  the `"unknown"` sentinel. `Schema::named` is removed; use `Schema::typed(name, ts_type)` or
  `Schema::anonymous(ts_type)`. `Schema::declared_name()` returns the alias name. A
  serialized `Schema` shows `null` where it showed `"unknown"`.
- `TsSchema::schema_name()` returns `Option<&'static str>`: `None`, the default, is an
  anonymous type. A hand-written impl returns `Some("Name")`. The derive output is
  unchanged in TypeScript.
- `manivelle::js::String` and `manivelle::js::Result` are removed: they shadowed the std
  names. `manivelle::js::Error` remains.
- The macro support items are reachable only through `#[doc(hidden)] manivelle::__private`
  (`__private::derive`, `__private::expect_object`, `__private::expect_array_len`,
  `__private::ObjectSchema`, `__private::schema_type_ref`, `__private::push_schema_dependency`,
  `__private::serde`). The nine `__xxx` re-exports and `manivelle::__serde` are removed.
  `codec::derive` is no longer a public module.

### Added

- `#[host_fn(name = "user.find")]` (feature `derive`): declares a host function
  from a plain `fn(input) -> Result<Output, EngineError>`. It generates the marker type
  (`FindUser`) with its `HostContract`, `HostFunctionSignature` and `HostFunction`
  impls, ready for `registry.function::<FindUser>()`. A function that cannot fail may
  return its output directly (or nothing) instead of a `Result`.
- `#[host_mod]` (feature `derive`), optional: on an inline module it prefixes the
  `#[host_fn]` names of its functions with the namespace (`#[host_mod(namespace = "math")]`,
  or the module's name when bare). Inside it, `#[host_fn]` takes the function's name when
  `name` is omitted, and `no_namespace` keeps `name` as the full contract name.
- `#[host_fn_with_ctx]` (function receiving the `Caller`) and `#[host_fn_async]` (function
  settling a `HostResolver` later), which generate the marker and a
  `register(&registry)` function.
- `ScriptExport` and `Engine::call_typed::<E>(script_id, args)`: the name, arguments and
  result of a script export declared once in Rust, so the call has no string to misspell.
- `HostContract::DOCS` and the `///` comments of a `#[host_fn]` function: they are written
  to `HostContractDescriptor::docs` and rendered as JSDoc in the generated declarations
  and SDK.
- `InMemoryHostContractRegistry::script_export::<E>()` (with `TsArgs` for the argument
  list): registers a `ScriptExport` so that the declarations and the SDK hold a
  `ScriptExports` type a script annotates its exports with, for `tsc` to check them.
- `manivelle run` shows the `console` output of the scripts (warnings and errors on
  stderr). While attached, the program's own default stderr output of `console` is
  silenced so a line shows once; a sink set with `set_console` still receives every line.
  The lines are flushed when the engine is dropped, so a program that ends right after a
  `console.log` still shows it (`std::process::exit` skips the drop).
- `manivelle check [DIR] [--packages DIR] [--from PROGRAM | --descriptors FILE] [--fix]`:
  validates packages without loading them (manifest, entry file, unique names, engine and
  dependency versions, cycles) and, with the program's contracts, **reads their TypeScript**:
  it flags a host function or event the code uses and the permissions do not list, a
  misspelled function or event (with the closest name), a permission that names no contract,
  a permission the code never uses, a `script_export` function the entry does not export, and
  computed access it cannot read, each with its file and line. `--fix` adds the permissions
  the code uses and the manifest lacks. The reading is static and best effort.
- The library part of it: `resolve_packages`, `analyze_project` (what a project uses, found
  with `oxc`'s parser and scope analysis, so a local named like a host namespace is not
  mistaken for it), `check_package`, `ContractNames` and `add_permissions`, usable from a
  `build.rs` or a test.
- `manivelle init` also writes a `manivelle.kdl` named after the project, with the program as
  its `target` and its host functions and events listed, commented out, under `permissions`.
- `#[host_event(name = "user.found")]` (feature `derive`): declares an event from its payload
  type, with `reply = Type` for a request; `#[host_mod]` prefixes event names too. The `///`
  comments of an event become JSDoc in the declarations and the SDK.
- `#[script_export(name = "run", args = (Tick,), output = Forecast)]` (feature `derive`):
  writes the `ScriptExport` impl of a struct.
- Packages: a `manivelle.kdl` manifest, in KDL 2 (`PackageManifest`), with the package's
  name, version, author, `engine` requirement, `depends`, `permissions`, `entry` and
  `target`, and `Engine::load_packages(&[dirs])`, which checks the whole set (unique names,
  engine and dependency versions, cycles) before loading anything, then loads each package
  as its own project, dependencies first. A package that fails does not stop the others,
  only its dependents. A script loaded with `load_script` or `load_project` needs no
  package and is not restricted.
- Package `permissions` are enforced: a package's script can call only the host functions,
  and listen only to the events, whose contract names it lists (`world.modify`, `world.*`,
  or `*`); a package that lists none reaches no host contract. A refused function is still
  there, and calling it throws `permission denied: package ...` (`EngineError::PermissionDenied`);
  `ctx.on` of a refused event throws the same.
- `Engine::setup_protocol` and `Engine::poll_protocol`: one call at startup that does
  what the `manivelle` tool asked (write the SDK for `init`, connect, load the packages),
  and one per frame that runs the tool's requests (export the SDK, list contracts and
  packages, reload) on the engine's own thread. The connection starts one thread that only
  reads and queues requests; it never touches the engine. Authenticated by a random token,
  bound to `127.0.0.1`, defined in `manivelle::protocol`. `export_sdk_if_requested` is
  kept and `setup_protocol` calls it.
- `manivelle run [DIR] [--no-packages] [--packages DIR] [--watch] [--target PATH]`: starts
  the target named by the manifest with its packages, or vanilla with `--no-packages`, and
  prints what loaded; `--watch` reloads changed package files while it runs.

### Fixed

- On Windows, a program that ended right after `Engine::setup_protocol` reset its connection
  to `manivelle run`, which lost the greeting and reported that the target exited before
  connecting. Dropping the engine now closes the connection in order.

## 0.1.2

### Added

- A per-script memory quota, `EngineOptions::script_memory_limit_bytes` (off by default,
  and then free): the engine charges each script for what it allocates while it runs
  and credits it when it frees it, so a script over its quota fails alone with an error
  that names it, counted as a fault, while the others of the engine keep their share.
  `Engine::script_memory_bytes` reads what a script holds. It is accounting inside one
  pool, not isolation: see [Untrusted Mods](docs/guides/untrusted-mods.md).

## 0.1.1

### Added

- `Engine::emit_to` and `Engine::request_to` deliver an event to the handlers of one
  script only.
- `Engine::emit_report` returns an `Emission`: how many scripts an event reached and the
  error of each script that failed, instead of only the first error of the emission.

## 0.1.0

First release under the name Manivelle. It continues `rustts` (deprecated, last
release 0.3.0); the history of `rustts` stays in that project's tags.

### Migration

- Coming from `rustts`: rename the crates, the `Vm*` types (`EngineError`,
  `EngineOptions`, `ContractValidation`, `UnknownFieldValidation`), the
  `#[manivelle(...)]` attributes, the `manivelle:env` module and the generated file
  names. See [Migrate From rustts](docs/guides/migrating-from-rustts.md).

### Added

- Embeddable TypeScript runtime: `oxc` transpiles, QuickJS runs scripts on the host's
  own thread through `Engine`, with no threads and no event loop.
- Typed host contracts (`HostFunction`, `HostCallback`, `HostContext`, `HostRequest`)
  registered through `TsSchema` and `JsEncode` / `JsDecode`, and the scripts'
  declarations and SDK generated from them (the `manivelle` command line tool).
- `#[derive(TsSchema)]` (feature `derive`) mirroring serde's wire format natively,
  with `#[manivelle(...)]` attributes for codec directions, the JSON opt-in, custom
  native codecs and schema overrides.
- Context groups (`load_script_in`, `load_project_in`), `ctx.hot` state across reloads,
  host-driven timers, `console`, async host functions resolved by the game loop,
  `Engine::interrupt_handle`, execution budgets, TypeScript source maps in errors,
  an optional on-disk transpile cache and `NativeBytes`.
- Web APIs in every script context (`ScriptBuiltins::web`): `structuredClone`,
  `TextEncoder` and `TextDecoder`, next to `atob`, `btoa` and `performance.now()`.
- A per-event index of the scripts that listen, so `emit` and `request` cost
  O(listeners) instead of O(scripts) (1000 scripts with 10 listeners: 13.3 to 3.5 us).
- Fault isolation: each script of an `emit`, `request`, `advance_timers` or `pump` gets
  an execution budget of its own, so a runaway script costs one timeout and the scripts
  after it still run. A script that runs out of its time or memory
  `EngineOptions::max_script_faults` times (3 by default) is quarantined, and
  `Engine::quarantined_scripts` lists it. See
  [Untrusted Mods](docs/guides/untrusted-mods.md).
- The `manivelle` tool (feature `cli`, `cargo install manivelle --features cli`):
  `manivelle init --from <program>` asks a program that opted in
  (`manivelle::export_sdk_if_requested`) for its scripting API and sets up a script
  project around the TypeScript declarations it gets; `manivelle sdk` writes them from
  a descriptors file.
- Hardening for untrusted scripts: values crossing into Rust as JSON nest at most 128
  levels (a cyclic value is an error, not a stack overflow), `TextEncoder` output counts
  against `memory_limit_bytes`, Promise jobs are charged to the script that queued them,
  and `EngineOptions` refuses a stack or memory limit of 0 (`EngineError::InvalidOptions`).

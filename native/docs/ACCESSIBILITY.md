# Accessibility record — keyboard-only completion

| | |
|---|---|
| Scope | Every P0 story in `docs/PRD.md` Groups A–E, plus the shell and accessibility stories of Groups F–G |
| Written by | T-33 (shell, tabs, palette, keyboard access) |
| Status | **Nothing in this repository has been compiled or run.** The shell in this environment exits `-1073741819` for every command, so no test runner, no window and no screen reader was used. Every status below is the result of reading the code, and the only statuses used are the two the task defines: a story **passes** when the code reaches it, and is **not yet reachable** otherwise. |

## How a status was decided

A story passes only when a keyboard user could complete it in the build these files describe. "The code exists" is not a pass: `Tabs` is implemented and unit-tested, but no document can be opened, so no tab can be created in a running window and every story that needs one is not yet reachable. The reason column names the missing piece rather than repeating that sentence.

Nothing here is a measurement. Timing claims, contrast ratios and screen-reader behaviour are not recorded, because none of them can be observed without a build.

## Story record — Groups A to E

| Story | Status | Why |
|---|---|---|
| A-1 Open a PDF from a native dialog | Not yet reachable | No task in `native/docs/PLAN.md` owns the open path. `CommandId::Open` is registered and disabled with reason "Opening a file arrives with the viewer. (T-34)"; no `rfd` dependency exists, and no job thread exists to parse off the UI thread. |
| A-2 Drag a PDF onto the window | Not yet reachable | No drop handler exists. Home says so in place of an affordance it cannot honour. |
| A-3 Recent files list | Not yet reachable | `state/prefs.rs` loads and trims the list and Home renders it, but nothing can open a file to populate it, and the remove / reveal actions are not built. |
| A-4 Cold start within 1000 ms | Not yet reachable | Nothing is compiled, so no start has been timed. The mechanism the target rests on is in place: `main.rs` never names pdfium. |
| B-1 Continuous vertical viewer | Not yet reachable | `ui/viewer.rs` arrives with T-34; the canvas is a labelled placeholder. |
| B-2 Thumbnail rail | Not yet reachable | `ui/rail.rs` arrives with T-34. |
| B-3 Page jump | Not yet reachable | Needs the viewer's scroll offset, which is per-tab state that nothing writes yet. |
| B-4 Zoom, fit width, ladder | Not yet reachable | `Zoom` and the ladder are implemented and tested, and `Mod++`, `Mod+-`, `Mod+0` dispatch to them, but no document can be opened for them to act on. |
| B-5 View rotation | Not yet reachable | `Tab::rotate_view` is wired to `Mod+R` / `Mod+Shift+R` and unit-tested; unreachable for the same reason as B-4. |
| B-6 Text selection and copy | Not yet reachable | `ui/text_layer.rs` arrives with T-34. |
| B-8 Paper-white page surface | Not yet reachable | `theme::PAGE` is `#FFFFFF` in both palettes and is the only page colour defined, but no page is painted. |
| C-1 Organize mode | Not yet reachable | `Mode::Organize` exists in `state/ui.rs` so the Escape chain has a layer to leave, but no Organize screen exists (T-35) and the mode switch is deliberately not drawn. |
| C-2 Multi-select | Not yet reachable | No selection model exists; `CommandContext::has_page_selection` is `false` by construction and says so at its definition. |
| C-3 Drag reorder with an Alt+Arrow equivalent | Not yet reachable | T-35. The Alt+Arrow keys are not bound, because binding a key to a command that cannot run is a key that does nothing. |
| C-4 Content rotation | Not yet reachable | `RotatePageClockwise` / `RotatePageCounterClockwise` are registered with `Rule::NeedsEditableSelection` and `pending: T-35`. |
| C-5 Delete pages with undo | Not yet reachable | `DeletePages` is registered and disabled with the selection reason first, then T-35. The undo stack itself is real (C-10). |
| C-6 Extract to a new document | Not yet reachable | `ExtractPages` is registered and pending T-35. |
| C-9 Dirty state in three signals | Not yet reachable | Two of the three are built: `format::tab_title` prefixes the ASCII marker and the status bar names unsaved changes. The accent Save button exists but is disabled, and no edit can be made to dirty a document. |
| C-10 Undo and redo | Not yet reachable | The mechanism is complete: each tab owns a `Session`, `Mod+Z` and `Mod+Shift+Z` dispatch to it, and a test asserts one tab's edit does not reach another. No document can be opened to edit. |
| D-1 Merge | Not yet reachable | `Merge` is registered, enabled by rule and pending T-37. |
| D-2 Split | Not yet reachable | Pending T-37. |
| D-3 Lossless compress | Not yet reachable | Pending T-37. |
| D-4 Metadata editor | Not yet reachable | Pending T-38. |
| E-1 Save with an atomic write-back | Not yet reachable | `Save` is registered with `Rule::NeedsEditableDocument` and pending T-36. `Session::mark_saved` exists; nothing writes a PDF from this crate. |
| E-2 Save a copy | Not yet reachable | Pending T-36. |
| E-3 Batch output folder, progress and cancel | Not yet reachable | Pending T-36 for the save path and T-37 for the batch dialogs. |
| E-5 Read-only or locked target | Not yet reachable | Needs a save attempt to fail; the message it would show is `ErrorCode::ReadOnly`'s, in `libellus-core/src/error.rs`. |
| E-6 External modification at save | Not yet reachable | Needs the save path and a fingerprint check (T-36). |

## Story record — Groups F and G

| Story | Status | Why |
|---|---|---|
| F-1 Command palette | Pass | `Mod+K` opens it, the search field takes focus once on open, at most eight rows are shown with a total match count, unavailable rows are disabled with their reason as visible text, arrows move the selection, Enter runs it, Escape closes it and focus returns to the control that opened it. The "opens in under 50 ms" clause is unmeasured. |
| F-2 Theme follows the OS | Not yet reachable | `ThemeChoice::System` exists and is the default, but `dark-light` is not a dependency, so `System` resolves to dark and does not track. The settings row says so rather than claiming to follow. |
| F-3 Shortcut sheet from live bindings | Pass | `Mod+/` and `F1` both open it; the sheet is generated from `input/commands.rs` and `input/shortcuts.rs`, so it cannot disagree with the keyboard. A test asserts every command appears in exactly one section and every row has a key column. |
| F-6 Zero network capability | Pass | `libellus-app` contains no socket, no update check and no telemetry; the dependency-tree audit is T-31's. Nothing was run to confirm egress is blocked. |
| G-1 Complete every P0 task keyboard-only | Not yet reachable | Follows from Groups A–E: the flows do not exist. What is reachable keyboard-only today is listed below. |
| G-2 Motion suppressed | Pass | Reduced motion is an explicit setting (PRD v1.1 FR-33), default off, and `theme::apply` sets `animation_time` to zero when it is on. There is no OS query to follow, and the settings row says that too. |

## Routes that exist in the keyboard model today

Every one of these goes through `input/keyboard.rs` into `AppState::run`, and `run` asks the registry before acting, so the palette, the toolbar and the keyboard cannot disagree.

| Key | What it does in this build |
|---|---|
| `Mod+K` | Opens the palette with focus in the search field. |
| `Mod+/`, `F1` | Opens the shortcut sheet. |
| `Mod+,` | Opens settings. |
| `Mod+Q` | Closes the window. |
| `Esc` | Dismisses the palette, then the modal, then leaves Organize mode. Nothing else consumes it. |
| `Mod+W`, `Mod+Tab`, `Mod+Shift+Tab`, `Mod+Z`, `Mod+Shift+Z`, `Mod++`, `Mod+-`, `Mod+0`, `Mod+R`, `Mod+Shift+R` | Registered and dispatchable; they refuse with a visible reason while no document is open, and the refusal appears in the status bar. |

A disabled command reached from the keyboard writes its reason to the status bar rather than doing nothing silently, which is what keeps a shortcut from being indistinguishable from a broken key.

## Known gaps

- **No accessibility tree.** AccessKit is not wired. `native/docs/PLAN.md` T-33 names this as the documented fallback, and PRD v1.1 §2 already refuses screen-reader parity. Widget labels come from the text each widget draws; `a11y::describe` draws the caption for a field so the label is visible as well as announced.
- **The modal focus trap is not enforced.** Tab can leave an open dialog and reach the shell behind it. Focus *return* after a modal is implemented; the trap is not.
- **The tab order is a table, not a mechanism.** `a11y::FOCUS_ORDER` names the six stops in the order a keyboard user meets them; nothing enforces that order, because egui derives it from widget placement.
- **No story in Groups A–E can be exercised**, because no document can be opened. This is the single largest gap in the build and it is a planning gap, not an implementation one: `native/docs/PLAN.md` assigns the viewer, Organize, the save path and the tool dialogs, and none of those tasks owns Home → file dialog → parse → tab.
- **Contrast is unmeasured.** The token pairs are the shipped product's (`src/styles/tokens.css`), but no ratio was computed here. The measured record is T-30's, and it has not been made.

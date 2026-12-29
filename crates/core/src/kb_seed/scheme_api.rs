//! @ai-caution: [architecture-debt] Over the 800-line ceiling (2391) and accepted in
//! `docs/AUDIT_BASELINE.json`. This is a *data table* — one entry per registered Scheme
//! primitive — not logic, and it is machine-checked against the VM's real registrations by
//! `every_registered_scheme_fn_has_a_scheme_api_doc`. It grows when the API grows, which is
//! correct. Split it only if the table itself becomes hard to navigate. See ROADMAP.md,
//! "Architecture Debt".
use mae_kb::{KnowledgeBase, Node, NodeKind};

/// Every documented Scheme API function: (name, signature, doc, example, category).
/// Module-level so parity guards (and any tooling) can iterate the exact set that
/// becomes `scheme:<name>` help nodes — see the `kb_sharing_actions_have_scheme_api_docs`
/// test that ties this to the command surface (principle #3).
pub(crate) const SCHEME_API_FUNCTIONS: &[(&str, &str, &str, &str, &str)] = &[
        // Buffer editing
        (
            "buffer-insert",
            "(buffer-insert TEXT)",
            "Insert TEXT at the current cursor position.",
            "(buffer-insert \"hello world\")",
            "buffer-editing",
        ),
        (
            "buffer-delete-range",
            "(buffer-delete-range START END)",
            "Delete characters from byte offset START to END.",
            "(buffer-delete-range 0 10)",
            "buffer-editing",
        ),
        (
            "buffer-replace-range",
            "(buffer-replace-range START END TEXT)",
            "Replace characters from START to END with TEXT.",
            "(buffer-replace-range 0 5 \"new\")",
            "buffer-editing",
        ),
        (
            "buffer-undo",
            "(buffer-undo)",
            "Undo the last edit in the active buffer.",
            "(buffer-undo)",
            "buffer-editing",
        ),
        (
            "buffer-redo",
            "(buffer-redo)",
            "Redo the last undone edit in the active buffer.",
            "(buffer-redo)",
            "buffer-editing",
        ),
        // Cursor / navigation
        (
            "cursor-goto",
            "(cursor-goto ROW COL)",
            "Move the cursor to absolute position (0-indexed).",
            "(cursor-goto 0 0) ; go to top-left",
            "navigation",
        ),
        (
            "open-file",
            "(open-file PATH)",
            "Open a file in a new buffer.",
            "(open-file \"/tmp/test.txt\")",
            "navigation",
        ),
        (
            "switch-to-buffer",
            "(switch-to-buffer IDX)",
            "Switch to the buffer at index IDX.",
            "(switch-to-buffer 0)",
            "navigation",
        ),
        // Buffer read
        (
            "buffer-line",
            "(buffer-line N)",
            "Return the text of line N (0-indexed) in the active buffer.",
            "(buffer-line 0) ; first line",
            "buffer-read",
        ),
        (
            "buffer-text-range",
            "(buffer-text-range START END)",
            "Return a substring of the active buffer from char START to END.",
            "(buffer-text-range 0 100)",
            "buffer-read",
        ),
        (
            "get-buffer-by-name",
            "(get-buffer-by-name NAME)",
            "Return the buffer index for NAME, or #f if not found.",
            "(get-buffer-by-name \"*scratch*\")",
            "buffer-read",
        ),
        // Commands
        (
            "define-command",
            "(define-command NAME DOC FN-NAME)",
            "Register a new command backed by a Scheme function.",
            "(define-command \"greet\" \"Say hello\" \"my-greet-fn\")",
            "commands",
        ),
        (
            "run-command",
            "(run-command NAME)",
            "Dispatch a registered command by name.",
            "(run-command \"save\")",
            "commands",
        ),
        (
            "command-exists?",
            "(command-exists? NAME)",
            "Return #t if a command with NAME is registered.",
            "(command-exists? \"save\") ; => #t",
            "commands",
        ),
        // Keymaps
        (
            "define-key",
            "(define-key MAP KEY COMMAND)",
            "Bind KEY in keymap MAP to COMMAND.",
            "(define-key \"normal\" \"g g\" \"goto-first-line\")",
            "keymaps",
        ),
        (
            "define-keymap",
            "(define-keymap NAME PARENT)",
            "Create a new keymap NAME inheriting from keymap PARENT.",
            "(define-keymap \"my-mode\" \"normal\")",
            "keymaps",
        ),
        (
            "undefine-key!",
            "(undefine-key! MAP KEY)",
            "Remove a key binding from a keymap.",
            "(undefine-key! \"normal\" \"q\")",
            "keymaps",
        ),
        (
            "keymap-bindings",
            "(keymap-bindings MAP-NAME)",
            "Return a list of (key command) pairs for a keymap.",
            "(keymap-bindings \"normal\")",
            "keymaps",
        ),
        // Options
        (
            "set-option!",
            "(set-option! KEY VALUE)",
            "Set a global editor option.",
            "(set-option! \"theme\" \"dracula\")",
            "options",
        ),
        (
            "set-local-option!",
            "(set-local-option! KEY VALUE)",
            "Set a buffer-local option on the active buffer.",
            "(set-local-option! \"word_wrap\" \"true\")",
            "options",
        ),
        (
            "get-option",
            "(get-option NAME)",
            "Return the current value of an option as a string, or #f.",
            "(get-option \"theme\") ; => \"dracula\"",
            "options",
        ),
        // Hooks
        (
            "add-hook!",
            "(add-hook! HOOK-NAME FN-NAME)",
            "Register FN-NAME to run when HOOK-NAME fires.",
            "(add-hook! \"buffer-open\" \"my-on-open\")",
            "hooks",
        ),
        (
            "remove-hook!",
            "(remove-hook! HOOK-NAME FN-NAME)",
            "Remove a function from a hook.",
            "(remove-hook! \"buffer-open\" \"my-on-open\")",
            "hooks",
        ),
        // Display
        (
            "set-status",
            "(set-status MSG)",
            "Set the status bar message.",
            "(set-status \"Done!\")",
            "display",
        ),
        (
            "set-theme",
            "(set-theme NAME)",
            "Switch the editor theme.",
            "(set-theme \"gruvbox\")",
            "display",
        ),
        (
            "message",
            "(message TEXT)",
            "Append TEXT to the *Messages* log buffer.",
            "(message \"Init complete\")",
            "display",
        ),
        // Visual buffer (canvas)
        (
            "visual-buffer-add-rect!",
            "(visual-buffer-add-rect! X Y W H FILL STROKE)",
            "Draw a rectangle on the visual canvas.",
            "(visual-buffer-add-rect! 10.0 10.0 100.0 50.0 \"#ff0000\" #f)",
            "visual",
        ),
        (
            "visual-buffer-clear!",
            "(visual-buffer-clear!)",
            "Clear all shapes from the visual canvas.",
            "(visual-buffer-clear!)",
            "visual",
        ),
        (
            "visual-buffer-add-line!",
            "(visual-buffer-add-line! X1 Y1 X2 Y2 COLOR THICKNESS)",
            "Draw a line on the visual canvas.",
            "(visual-buffer-add-line! 0.0 0.0 100.0 100.0 \"white\" 2.0)",
            "visual",
        ),
        (
            "visual-buffer-add-circle!",
            "(visual-buffer-add-circle! CX CY R FILL STROKE)",
            "Draw a circle on the visual canvas.",
            "(visual-buffer-add-circle! 50.0 50.0 25.0 \"blue\" #f)",
            "visual",
        ),
        (
            "visual-buffer-add-text!",
            "(visual-buffer-add-text! X Y TEXT FONT-SIZE COLOR)",
            "Draw text on the visual canvas.",
            "(visual-buffer-add-text! 10.0 20.0 \"Hello\" 16.0 \"white\")",
            "visual",
        ),
        // Shell
        (
            "shell-send-input",
            "(shell-send-input BUF-IDX TEXT)",
            "Send TEXT to the PTY of a terminal buffer.",
            "(shell-send-input 1 \"ls\\n\")",
            "shell",
        ),
        (
            "shell-cwd",
            "(shell-cwd BUF-IDX)",
            "Return the current working directory of a shell buffer.",
            "(shell-cwd 1)",
            "shell",
        ),
        (
            "shell-read-output",
            "(shell-read-output BUF-IDX MAX-LINES)",
            "Read the last MAX-LINES from a shell buffer's viewport.",
            "(shell-read-output 1 20)",
            "shell",
        ),
        // File I/O
        (
            "read-file",
            "(read-file PATH)",
            "Read a UTF-8 file as a string. Raises an error if it is missing, not UTF-8, or larger than the option scheme_read_file_max_bytes (default 1 MiB, enforced while reading).",
            "(read-file \"/etc/hostname\")",
            "file-io",
        ),
        (
            "list-directory-recursive",
            "(list-directory-recursive PATH [MAX-DEPTH])",
            "Every entry under PATH as (relative-path is-dir?) pairs: a directory just before its contents, siblings sorted. Never follows symbolic links; more entries than scheme_directory_walk_max_entries is an error, never a partial list.",
            "(list-directory-recursive \"/srv/notes\" 2)",
            "file-io",
        ),
        (
            "regex-match?",
            "(regex-match? PATTERN STRING)",
            "#t if PATTERN matches anywhere in STRING. Linear-time (Rust regex crate syntax); a pattern compiling past scheme_regex_size_limit is an error.",
            "(regex-match? \"^[0-9]{4}-\" \"2026-11-29\")",
            "string-utils",
        ),
        (
            "regex-find-all",
            "(regex-find-all PATTERN STRING)",
            "Every non-overlapping match of PATTERN in STRING, as strings.",
            "(regex-find-all \"#\\\\w+\" \"tags: #ops #db\")",
            "string-utils",
        ),
        (
            "regex-captures",
            "(regex-captures PATTERN STRING)",
            "The first match's groups as a list, the whole match first; #f for a group that took no part, and #f if PATTERN does not match.",
            "(regex-captures \"(\\\\w+)=(\\\\d+)\" \"port=80\")",
            "string-utils",
        ),
        (
            "regex-captures-all",
            "(regex-captures-all PATTERN STRING)",
            "Every non-overlapping match's groups, each as regex-captures returns them.",
            "(regex-captures-all \"(\\\\d)\" \"1 2 3\")",
            "string-utils",
        ),
        (
            "regex-replace",
            "(regex-replace PATTERN STRING REPLACEMENT)",
            "STRING with every match of PATTERN replaced; in REPLACEMENT, $1 and ${name} stand for groups and $$ for a dollar sign.",
            "(regex-replace \"(\\\\w+)@(\\\\w+)\" \"ana@lab\" \"$2:$1\")",
            "string-utils",
        ),
        (
            "regex-split",
            "(regex-split PATTERN STRING)",
            "STRING split at every match of PATTERN, as strings; empty pieces are kept.",
            "(regex-split \",\\\\s*\" \"a, b,,c\")",
            "string-utils",
        ),
        (
            "file-exists?",
            "(file-exists? PATH)",
            "Return #t if PATH exists on disk.",
            "(file-exists? \"/tmp/test.txt\")",
            "file-io",
        ),
        (
            "list-directory",
            "(list-directory PATH)",
            "Return PATH's entries as (name is-dir?) pairs, sorted by name. Raises an error if PATH cannot be read; symbolic links are not followed.",
            "(list-directory \"/tmp\")",
            "file-io",
        ),
        // Packages
        (
            "provide-feature",
            "(provide-feature FEATURE)",
            "Mark FEATURE as loaded in the package system.",
            "(provide-feature \"my-package\")",
            "packages",
        ),
        (
            "featurep",
            "(featurep FEATURE)",
            "Return #t if FEATURE has been loaded.",
            "(featurep \"my-package\")",
            "packages",
        ),
        (
            "require-feature",
            "(require-feature FEATURE)",
            "Request loading of FEATURE from the load-path.",
            "(require-feature \"my-package\")",
            "packages",
        ),
        (
            "load-path",
            "(load-path)",
            "Return the current load-path as a list of directory strings.",
            "(load-path)",
            "packages",
        ),
        (
            "add-to-load-path!",
            "(add-to-load-path! DIR)",
            "Prepend DIR to the load-path.",
            "(add-to-load-path! \"~/.config/mae/lisp\")",
            "packages",
        ),
        (
            "autoload",
            "(autoload COMMAND FEATURE DOC)",
            "Register a command that auto-loads FEATURE on first use.",
            "(autoload \"my-cmd\" \"my-pkg\" \"Does something\")",
            "packages",
        ),
        // Buffer introspection
        (
            "current-buffer-name",
            "(current-buffer-name)",
            "Return the name of the active buffer as a string.",
            "(current-buffer-name) ; => \"main.rs\"",
            "buffer-read",
        ),
        (
            "current-buffer-file",
            "(current-buffer-file)",
            "Return the file path of the active buffer, or #f if unsaved.",
            "(current-buffer-file) ; => \"/home/user/src/main.rs\"",
            "buffer-read",
        ),
        (
            "create-buffer",
            "(create-buffer NAME)",
            "Create a new empty buffer with the given name and return its index.",
            "(create-buffer \"*notes*\")",
            "buffer-editing",
        ),
        (
            "kill-buffer-by-name",
            "(kill-buffer-by-name NAME)",
            "Close the buffer matching NAME.",
            "(kill-buffer-by-name \"*scratch*\")",
            "buffer-editing",
        ),
        // Cursor position
        (
            "current-line-number",
            "(current-line-number)",
            "Return the current cursor line number (0-indexed).",
            "(current-line-number) ; => 42",
            "navigation",
        ),
        (
            "current-column",
            "(current-column)",
            "Return the current cursor column (0-indexed).",
            "(current-column) ; => 10",
            "navigation",
        ),
        (
            "point",
            "(point)",
            "Return the cursor position as a byte offset from the start of the buffer.",
            "(point) ; => 1024",
            "navigation",
        ),
        (
            "point-min",
            "(point-min)",
            "Return the minimum valid byte offset (always 0).",
            "(point-min) ; => 0",
            "navigation",
        ),
        (
            "point-max",
            "(point-max)",
            "Return the maximum valid byte offset (end of buffer).",
            "(point-max) ; => 5678",
            "navigation",
        ),
        (
            "line-beginning-position",
            "(line-beginning-position)",
            "Return the byte offset of the beginning of the current line.",
            "(line-beginning-position)",
            "navigation",
        ),
        (
            "line-end-position",
            "(line-end-position)",
            "Return the byte offset of the end of the current line.",
            "(line-end-position)",
            "navigation",
        ),
        // Region / selection
        (
            "region-active?",
            "(region-active?)",
            "Return #t if a visual selection (region) is currently active.",
            "(when (region-active?) (message \"Selection active\"))",
            "navigation",
        ),
        (
            "region-beginning",
            "(region-beginning)",
            "Return the byte offset of the start of the active region, or #f.",
            "(region-beginning)",
            "navigation",
        ),
        (
            "region-end",
            "(region-end)",
            "Return the byte offset of the end of the active region, or #f.",
            "(region-end)",
            "navigation",
        ),
        (
            "get-selection",
            "(get-selection)",
            "Return the text of the active visual selection, or #f if none.",
            "(get-selection) ; => \"selected text\"",
            "navigation",
        ),
        // Module system
        (
            "define-option!",
            "(define-option! NAME KIND DEFAULT DOC)",
            "Register a new editor option with type, default value, and documentation.",
            "(define-option! \"my-indent\" \"integer\" \"4\" \"Indentation width\")",
            "modules",
        ),
        (
            "register-module!",
            "(register-module! NAME VERSION)",
            "Register a loaded module (name + version) in the module registry.",
            "(register-module! \"my-module\" \"0.1.0\")",
            "modules",
        ),
        (
            "module-loaded?",
            "(module-loaded? NAME)",
            "Return #t if the named module is currently loaded.",
            "(module-loaded? \"org\") ; => #t",
            "modules",
        ),
        (
            "module-version",
            "(module-version NAME)",
            "Return the version string of a loaded module, or #f.",
            "(module-version \"org\") ; => \"0.1.0\"",
            "modules",
        ),
        (
            "module-list",
            "(module-list)",
            "Return a list of all loaded module names.",
            "(module-list) ; => (\"org\" \"markdown\" ...)",
            "modules",
        ),
        (
            "module-flags",
            "(module-flags NAME)",
            "Return the flags alist for a loaded module.",
            "(module-flags \"org\")",
            "modules",
        ),
        (
            "mae-declared-modules",
            "(mae-declared-modules)",
            "Return a list of all modules declared via mae-declare-module!.",
            "(mae-declared-modules)",
            "modules",
        ),
        (
            "mae-declare-module!",
            "(mae-declare-module! NAME FLAGS)",
            "Declare a module to be loaded by the module system. FLAGS is a list of feature-flag strings.",
            "(mae-declare-module! \"org\" '(\"+journal\"))",
            "modules",
        ),
        (
            "mae-declare-package!",
            "(mae-declare-package! NAME SOURCE PIN DISABLE)",
            "Declare a third-party package dependency. SOURCE/PIN may be empty strings; DISABLE is a boolean.",
            "(mae-declare-package! \"my-package\" \"\" \"\" #f)",
            "modules",
        ),
        // Module cleanup
        (
            "undefine-command!",
            "(undefine-command! NAME)",
            "Remove a command from the command registry.",
            "(undefine-command! \"my-old-command\")",
            "modules",
        ),
        (
            "undefine-option!",
            "(undefine-option! NAME)",
            "Remove an option from the option registry.",
            "(undefine-option! \"obsolete-option\")",
            "modules",
        ),
        (
            "unload-feature",
            "(unload-feature NAME)",
            "Mark a feature as unloaded in the package system.",
            "(unload-feature \"my-package\")",
            "modules",
        ),
        // AI tool registration
        (
            "register-ai-tool!",
            "(register-ai-tool! NAME DESCRIPTION HANDLER PERMISSION-TIER)",
            "Register a custom AI tool backed by a Scheme function. PERMISSION-TIER is the required tier (e.g. \"read\", \"write\").",
            "(register-ai-tool! \"my-tool\" \"Does something\" \"my-handler-fn\" \"write\")",
            "ai-tools",
        ),
        (
            "ai-tool-param!",
            "(ai-tool-param! TOOL-NAME PARAM-NAME TYPE DESCRIPTION)",
            "Add a parameter definition to a registered AI tool. Mark it required with ai-tool-require!.",
            "(ai-tool-param! \"my-tool\" \"query\" \"string\" \"Search query\")",
            "ai-tools",
        ),
        (
            "ai-tool-require!",
            "(ai-tool-require! TOOL-NAME PARAM-NAME)",
            "Mark a previously-added parameter of an AI tool as required.",
            "(ai-tool-require! \"my-tool\" \"query\")",
            "ai-tools",
        ),
        // KB authoring
        (
            "define-kb-node!",
            "(define-kb-node! ID TITLE BODY)",
            "Create or update a knowledge base node from Scheme.",
            "(define-kb-node! \"concept:my-topic\" \"My Topic\" \"Body text\")",
            "kb-authoring",
        ),
        (
            "kb-agenda",
            "(kb-agenda FILTER [ARGS])",
            "Query the KB graph via CozoDB Datalog. Filters: todo, priority, tag, orphan, stale, dead-end, custom.",
            "(kb-agenda \"orphan\")  ;; or (kb-agenda \"todo\" \"TODO\")",
            "kb-graph",
        ),
        (
            "kb-history",
            "(kb-history NODE-ID)",
            "Show version history for a KB node. Requires CozoDB backend.",
            "(kb-history \"concept:buffer\")",
            "kb-graph",
        ),
        (
            "kb-restore",
            "(kb-restore NODE-ID VERSION)",
            "Restore a KB node to a previous version with integrity verification.",
            "(kb-restore \"concept:buffer\" 2)",
            "kb-graph",
        ),
        (
            "kb-raw-query",
            "(kb-raw-query DATALOG-STRING)",
            "Execute a raw CozoDB Datalog query against the knowledge base.",
            "(kb-raw-query \"?[id, title] := *nodes{id, title, kind}, kind = \\\"concept\\\"\")",
            "kb-graph",
        ),
        // KB sharing / collaboration lifecycle
        (
            "kb-share",
            "(kb-share [KB-NAME])",
            "Share a knowledge base for collaborative editing (defaults to the primary KB).",
            "(kb-share) ; or (kb-share \"my-kb\")",
            "kb-sharing",
        ),
        (
            "kb-join",
            "(kb-join KB-ID)",
            "Join a shared knowledge base advertised by the daemon.",
            "(kb-join \"alice-kb\")",
            "kb-sharing",
        ),
        (
            "kb-leave",
            "(kb-leave KB-ID)",
            "Leave a shared knowledge base. The local copy is preserved.",
            "(kb-leave \"alice-kb\")",
            "kb-sharing",
        ),
        (
            "kb-add-member",
            "(kb-add-member KB-ID FINGERPRINT [ROLE])",
            "Add a peer to a shared KB by fingerprint (owner-only). ROLE defaults to \"editor\".",
            "(kb-add-member \"my-kb\" \"ab:cd:ef\" \"viewer\")",
            "kb-sharing",
        ),
        (
            "kb-remove-member",
            "(kb-remove-member KB-ID FINGERPRINT)",
            "Remove a peer from a shared KB by fingerprint (owner-only).",
            "(kb-remove-member \"my-kb\" \"ab:cd:ef\")",
            "kb-sharing",
        ),
        (
            "kb-approve",
            "(kb-approve KB-ID FINGERPRINT [ROLE])",
            "Approve a pending join request by fingerprint at a role (owner-only). ROLE defaults to \"editor\".",
            "(kb-approve \"my-kb\" \"ab:cd:ef\" \"editor\")",
            "kb-sharing",
        ),
        (
            "kb-set-policy",
            "(kb-set-policy KB-ID POLICY)",
            "Set a shared KB's join policy (owner-only): restrictive | invite | permissive.",
            "(kb-set-policy \"my-kb\" \"invite\")",
            "kb-sharing",
        ),
        (
            "kb-sharing-status",
            "(kb-sharing-status)",
            "Return a JSON snapshot of this peer's KB-sharing state (members, roles, policy, pending requests, my role/epoch). Parse it Scheme-side.",
            "(kb-sharing-status)",
            "kb-sharing",
        ),
        (
            "kb-set-encryption",
            "(kb-set-encryption KB-ID MODE)",
            "Enable E2E content encryption on an owned KB (owner-only, one-way): MODE = \"e2e\". Protects node CONTENT from non-members/relay; does NOT provide forward secrecy, hide metadata, or protect already-shared plaintext — enable before sharing. Lost identity key = permanent loss.",
            "(kb-set-encryption \"team-kb\" \"e2e\")",
            "kb-sharing",
        ),
        (
            "kb-block-member",
            "(kb-block-member KB-ID FINGERPRINT)",
            "Block a peer from a shared KB by fingerprint (owner-only). A block is stronger than remove: it fences the fingerprint out even if re-invited.",
            "(kb-block-member \"my-kb\" \"ab:cd:ef\")",
            "kb-sharing",
        ),
        (
            "kb-unblock-member",
            "(kb-unblock-member KB-ID FINGERPRINT)",
            "Lift a block on a peer's fingerprint (owner-only). They can be re-added or re-approved afterward.",
            "(kb-unblock-member \"my-kb\" \"ab:cd:ef\")",
            "kb-sharing",
        ),
        (
            "kb-share-p2p",
            "(kb-share-p2p [KB-ID])",
            "Mint a shareable P2P join ticket (magnet link) for a KB and RETURN the mae://join/… string (defaults to the primary KB). Synchronous daemon control-socket call; requires a daemon with P2P enabled.",
            "(kb-share-p2p \"notes\")",
            "kb-sharing",
        ),
        (
            "kb-join-ticket",
            "(kb-join-ticket TICKET)",
            "Queue a P2P join from a mae://join/… ticket and RETURN the daemon's confirmation; the background dialer connects + pulls the KB after the owner approves. Alias: kb-join-p2p.",
            "(kb-join-ticket \"mae://join/…\")",
            "kb-sharing",
        ),
        (
            "kb-join-p2p",
            "(kb-join-p2p TICKET)",
            "Parity alias of kb-join-ticket (matches the kb-join-p2p command surface). Queue a P2P join from a mae://join/… ticket.",
            "(kb-join-p2p \"mae://join/…\")",
            "kb-sharing",
        ),
        // Identity / collab actions (ADR-040 identity arc)
        (
            "collab-rotate-identity",
            "(collab-rotate-identity)",
            "Rotate this peer's collab identity key across every KB it owns/belongs to (ADR-040). Cross-signs the successor; for owned KBs also re-wraps the content key. Authorize the new key on the daemon out-of-band, then reconnect.",
            "(collab-rotate-identity)",
            "kb-sharing",
        ),
        (
            "collab-register-recovery-key",
            "(collab-register-recovery-key)",
            "Register an offline recovery key across your KBs (ADR-040 §Recovery-key). Back up the saved recovery key OFFLINE — it can later authorize a rebind onto a fresh primary if the current key is lost or compromised.",
            "(collab-register-recovery-key)",
            "kb-sharing",
        ),
        (
            "collab-recover-identity",
            "(collab-recover-identity RECOVERY-KEY-PATH OLD-FINGERPRINT)",
            "Recover a lost identity via a pre-registered offline recovery key. RECOVERY-KEY-PATH is the dir holding the restored recovery id_ed25519; OLD-FINGERPRINT is the lost key's SHA256:…. Authors a recovery-signed rebind so a fresh primary inherits the lost seats.",
            "(collab-recover-identity \"/mnt/usb/recovery\" \"SHA256:abc…\")",
            "kb-sharing",
        ),
        (
            "collab-connect",
            "(collab-connect [ADDR])",
            "Connect to a collaboration daemon. Optional ADDR (host:port) overrides the configured server.",
            "(collab-connect \"127.0.0.1:9473\")",
            "kb-sharing",
        ),
        (
            "collab-disconnect",
            "(collab-disconnect)",
            "Disconnect from the collaboration daemon.",
            "(collab-disconnect)",
            "kb-sharing",
        ),
        (
            "collab-share",
            "(collab-share)",
            "Share the active buffer for collaborative editing (parity with the :collab-share command and the collab_share MCP tool).",
            "(collab-share)",
            "kb-sharing",
        ),
        (
            "collab-sync",
            "(collab-sync)",
            "Force a sync of shared buffers with the daemon now.",
            "(collab-sync)",
            "kb-sharing",
        ),
        (
            "collab-doctor",
            "(collab-doctor)",
            "Run collaboration connectivity diagnostics and report the results.",
            "(collab-doctor)",
            "kb-sharing",
        ),
        (
            "collab-list",
            "(collab-list)",
            "List shared documents advertised by the connected daemon.",
            "(collab-list)",
            "kb-sharing",
        ),
        (
            "collab-discover",
            "(collab-discover)",
            "Discover MAE collaboration peers on the local network via mDNS.",
            "(collab-discover)",
            "kb-sharing",
        ),
        (
            "kb-pending",
            "(kb-pending KB-ID)",
            "List pending join requests for a shared KB by id (owner-only view; the same set surfaced in kb-sharing-status).",
            "(kb-pending \"team-kb\")",
            "kb-sharing",
        ),
        (
            "kb-list-remote",
            "(kb-list-remote)",
            "List shared KBs advertised by the connected daemon.",
            "(kb-list-remote)",
            "kb-sharing",
        ),
        // Daemon capability model (ADR-035)
        (
            "daemon-available?",
            "(daemon-available?)",
            "Return #t when a daemon is present (control or read layer) right now, #f otherwise. The same capability model the AI peer (daemon_status MCP tool) and editor surfaces read.",
            "(if (daemon-available?) (kb-share-p2p \"notes\") (set-status \"start a daemon first\"))",
            "kb-sharing",
        ),
        (
            "daemon-status",
            "(daemon-status)",
            "Return a JSON snapshot of daemon state + per-feature availability (mode, present/connected/hosting, and each daemon-dependent feature's requirement + availability with reason/fix). Parse it Scheme-side.",
            "(daemon-status)",
            "kb-sharing",
        ),
        (
            "feature-available?",
            "(feature-available? FEATURE-ID)",
            "Return a JSON object describing a daemon-dependent feature's availability by id (e.g. \"p2p-sharing\", \"continuous-sync\", \"kb-hosting\"): {available, requirement, reason, fix}. Lets scripts gate on a Requires/Recommends feature with an actionable reason.",
            "(feature-available? \"p2p-sharing\")",
            "kb-sharing",
        ),
        // Advice system
        (
            "advice-add!",
            "(advice-add! COMMAND WHERE FN-NAME)",
            "Add advice to a command. WHERE is :before or :after.",
            "(advice-add! \"save\" :before \"my-before-save\")",
            "advice",
        ),
        (
            "advice-remove!",
            "(advice-remove! COMMAND FN-NAME)",
            "Remove advice (by advising function name) from a command.",
            "(advice-remove! \"save\" \"my-before-save\")",
            "advice",
        ),
        // Deprecation
        (
            "deprecate-function!",
            "(deprecate-function! OLD-NAME NEW-NAME SINCE)",
            "Mark OLD-NAME as deprecated in favor of NEW-NAME since version SINCE. Emits a warning on use.",
            "(deprecate-function! \"old-fn\" \"new-fn\" \"0.14.0\")",
            "modules",
        ),
        (
            "check-deprecated",
            "(check-deprecated NAME)",
            "Check if NAME is deprecated. Returns the replacement name or #f.",
            "(check-deprecated \"old-fn\") ; => \"new-fn\"",
            "modules",
        ),
        // String utilities
        (
            "string-split",
            "(string-split STR DELIMITER)",
            "Split STR by DELIMITER, returning a list of strings.",
            "(string-split \"a,b,c\" \",\") ; => (\"a\" \"b\" \"c\")",
            "string-utils",
        ),
        (
            "string-join",
            "(string-join LIST SEPARATOR)",
            "Join a list of strings with SEPARATOR.",
            "(string-join '(\"a\" \"b\" \"c\") \",\") ; => \"a,b,c\"",
            "string-utils",
        ),
        (
            "string-trim",
            "(string-trim STR)",
            "Remove leading and trailing whitespace from STR.",
            "(string-trim \"  hello  \") ; => \"hello\"",
            "string-utils",
        ),
        (
            "string-contains?",
            "(string-contains? HAYSTACK NEEDLE)",
            "Return #t if HAYSTACK contains NEEDLE.",
            "(string-contains? \"hello world\" \"world\") ; => #t",
            "string-utils",
        ),
        (
            "string-replace",
            "(string-replace STR OLD NEW)",
            "Replace all occurrences of OLD with NEW in STR.",
            "(string-replace \"foo bar foo\" \"foo\" \"baz\") ; => \"baz bar baz\"",
            "string-utils",
        ),
        (
            "string-upcase",
            "(string-upcase STR)",
            "Return STR converted to uppercase.",
            "(string-upcase \"hello\") ; => \"HELLO\"",
            "string-utils",
        ),
        (
            "string-downcase",
            "(string-downcase STR)",
            "Return STR converted to lowercase.",
            "(string-downcase \"HELLO\") ; => \"hello\"",
            "string-utils",
        ),
        // Shell
        (
            "shell-command",
            "(shell-command CMD)",
            "Execute CMD in a subprocess and return its stdout as a string.",
            "(shell-command \"date\") ; => \"Mon May 12 ...\"",
            "shell",
        ),
        (
            "append-line!",
            "(append-line! PATH LINE)",
            "Append LINE and a newline to the file PATH as one write, durable (fdatasync) when it returns; #t. A file it creates is 0600 and its directory is synced too. Never follows a symlink at PATH; refuses a LINE holding a line break. For append-only logs (JSONL).",
            "(append-line! \"/var/tmp/run/log.jsonl\" (json-encode '((\"event\" . \"attempt\"))))",
            "file-io",
        ),
        (
            "sha256",
            "(sha256 DATA)",
            "Lower-case hex SHA-256 of DATA: a string (its UTF-8 bytes) or a bytevector.",
            "(sha256 \"abc\") ; => \"ba7816bf...\"",
            "string-utils",
        ),
        (
            "sha256-file",
            "(sha256-file PATH)",
            "Lower-case hex SHA-256 of the file at PATH, read in chunks.",
            "(sha256-file \"/var/tmp/run/evidence.txt\")",
            "file-io",
        ),
        (
            "iso8601->seconds",
            "(iso8601->seconds STR)",
            "Unix seconds of an RFC 3339 date-time with Z or an offset, or of a YYYY-MM-DD date (midnight UTC); a fraction is floored. A time without an offset is refused.",
            "(iso8601->seconds \"2026-11-28T16:00:00+01:00\") ; => 1795878000",
            "string-utils",
        ),
        (
            "seconds->iso8601",
            "(seconds->iso8601 N)",
            "Unix seconds N as an RFC 3339 UTC date-time: YYYY-MM-DDTHH:MM:SSZ.",
            "(seconds->iso8601 1795878000) ; => \"2026-11-28T15:00:00Z\"",
            "string-utils",
        ),
        (
            "iso8601-duration->seconds",
            "(iso8601-duration->seconds STR)",
            "Seconds in an ISO-8601 duration, PnW or PnDTnHnMnS with integers (a day is 86400 s). Years and months are refused: their length depends on the date they start from.",
            "(iso8601-duration->seconds \"P30D\") ; => 2592000",
            "string-utils",
        ),
        (
            "org-tables",
            "(org-tables TEXT)",
            "The org tables in TEXT (typically a KB node's body), read by MAE's org parser with the KB's parse options. One alist per table: name (#+NAME or #f), headlines (the headline titles it sits under, outermost first), line (its first row's 1-based line), header (the first row's cells when a rule follows it, else #f), rows (each ((line . N) (cells . (STRING ...))), cells trimmed with links and markup as written). Rule rows are not rows.",
            "(org-tables (list-ref (kb-get \"flow:dns\") 3))",
            "string-utils",
        ),
        (
            "process-run",
            "(process-run ARGV ENV TIMEOUT-MS [CWD])",
            "Run one program without a shell. ARGV is a list of strings whose first is an absolute path (no PATH lookup); ENV is the complete environment as (NAME . VALUE) strings (nothing inherited); TIMEOUT-MS is 1..=600000; CWD defaults to /; stdin is empty. At the deadline the program's whole process group is killed, as is anything it leaves running. Returns an alist: status (exited | signalled | timed-out | spawn-failed), exit, signal, error, stdout and stderr as bytevectors (exact bytes, 1 MiB each at most), stdout-truncated, stderr-truncated, output-abandoned, elapsed-ms. Blocks until done. Shell tier.",
            "(cdr (assq 'stdout (process-run '(\"/usr/bin/dig\" \"+short\" \"example.org\") '((\"PATH\" . \"/nonexistent\")) 5000)))",
            "shell",
        ),
        // Agenda
        (
            "agenda-add!",
            "(agenda-add! FILE)",
            "Add an org file to the agenda sources list.",
            "(agenda-add! \"~/org/todo.org\")",
            "agenda",
        ),
        (
            "agenda-remove!",
            "(agenda-remove! FILE)",
            "Remove an org file from the agenda sources list.",
            "(agenda-remove! \"~/org/todo.org\")",
            "agenda",
        ),
        (
            "agenda-list",
            "(agenda-list)",
            "Return the list of current agenda source files.",
            "(agenda-list) ; => (\"/home/user/org/todo.org\" ...)",
            "agenda",
        ),
        // Recent files
        (
            "recent-files-add!",
            "(recent-files-add! PATH)",
            "Add PATH to the recent files list.",
            "(recent-files-add! \"/tmp/test.txt\")",
            "navigation",
        ),
        (
            "recent-projects-add!",
            "(recent-projects-add! PATH)",
            "Add PATH to the recent projects list.",
            "(recent-projects-add! \"~/src/my-project\")",
            "navigation",
        ),
        // Display policy
        (
            "display-buffer-policy",
            "(display-buffer-policy KIND)",
            "Query the active display rule for a BufferKind. Returns a string like \"reuse-or-split:vertical:0.5\" or \"avoid-conversation\".",
            "(display-buffer-policy \"help\")",
            "configuration",
        ),
        (
            "set-display-rule!",
            "(set-display-rule! KIND ACTION)",
            "Override the display policy for a BufferKind. ACTION formats: \"replace-focused\", \"avoid-conversation\", \"hidden\", \"reuse-or-split:vertical:0.5\".",
            "(set-display-rule! \"help\" \"replace-focused\")",
            "configuration",
        ),
        // Testing framework (mae-test.scm)
        (
            "describe-group",
            "(describe-group NAME THUNK)",
            "BDD grouping — sets a group prefix for nested it-test blocks. THUNK is a zero-argument lambda that registers tests.",
            "(describe-group \"My feature\" (lambda () (it-test \"works\" (lambda () (should #t)))))",
            "testing",
        ),
        (
            "it-test",
            "(it-test NAME THUNK)",
            "Register a test within a describe-group. NAME is prefixed with the group name. THUNK is the test body.",
            "(it-test \"inserts text\" (lambda () (buffer-insert \"hello\") (should-equal (buffer-string) \"hello\")))",
            "testing",
        ),
        (
            "should",
            "(should VAL)",
            "Assert VAL is truthy. Signals an error on failure.",
            "(should (> 3 2))",
            "testing",
        ),
        (
            "should-not",
            "(should-not VAL)",
            "Assert VAL is falsy. Signals an error on failure.",
            "(should-not (= 1 2))",
            "testing",
        ),
        (
            "should-equal",
            "(should-equal A B)",
            "Assert A equals B (using equal?). Error message includes expected vs actual values.",
            "(should-equal (buffer-string) \"expected text\")",
            "testing",
        ),
        (
            "should-contain",
            "(should-contain HAYSTACK NEEDLE)",
            "Assert HAYSTACK string contains NEEDLE substring.",
            "(should-contain (buffer-string) \"hello\")",
            "testing",
        ),
        (
            "should-error",
            "(should-error THUNK)",
            "Assert THUNK signals an error. Passes if an error is raised, fails if THUNK returns normally.",
            "(should-error (lambda () (error \"expected\")))",
            "testing",
        ),
        (
            "should-match",
            "(should-match HAYSTACK PATTERN)",
            "Assert HAYSTACK string contains PATTERN substring. Alias for should-contain with pattern-oriented naming.",
            "(should-match (buffer-string) \"hello\")",
            "testing",
        ),
        (
            "before-each",
            "(before-each HOOK-FN)",
            "Register a setup function for the current describe scope. Called before each it-test.",
            "(before-each (lambda () (create-buffer \"*test*\")))",
            "testing",
        ),
        (
            "after-each",
            "(after-each HOOK-FN)",
            "Register a teardown function for the current describe scope. Called after each it-test.",
            "(after-each (lambda () (kill-buffer-by-name \"*test*\")))",
            "testing",
        ),
        (
            "wait-until",
            "(wait-until PRED TIMEOUT-MS)",
            "Poll PRED every 50ms, sleeping between checks (event-loop-aware). Returns #t on success, signals error on timeout.",
            "(wait-until (lambda () (file-exists? \"/tmp/result.txt\")) 5000)",
            "testing",
        ),

        // --- 2026-07 gap-closing pass: registered but previously undocumented ---
        // (found via /mae-audit's Scheme-API-KB-doc-coverage-gap item; see ROADMAP.md)

        // Cursor / navigation
        (
            "goto-char",
            "(goto-char OFFSET)",
            "Move the cursor to the character OFFSET in the active buffer (0-based). The setter counterpart to `point`.",
            "(goto-char 0) ; jump to the start of the buffer",
            "navigation",
        ),
        (
            "current-mode",
            "(current-mode)",
            "Return the active buffer's current editing mode as a string (e.g. \"Normal\", \"Insert\", \"Visual\").",
            "(when (equal? (current-mode) \"Insert\") (message \"still typing\"))",
            "navigation",
        ),

        // Buffer read
        (
            "buffer-string",
            "(buffer-string)",
            "Full text of the active buffer, always freshly read from live editor state.",
            "(string-length (buffer-string)) ; => character count of the active buffer",
            "buffer-read",
        ),
        (
            "buffer-text",
            "(buffer-text NAME)",
            "Full text of the buffer named NAME (matches by exact name or suffix), or #f if no such buffer is open.",
            "(buffer-text \"*scratch*\")",
            "buffer-read",
        ),

        // Buffer editing
        (
            "buffer-undo-boundary",
            "(buffer-undo-boundary)",
            "Insert an undo boundary in the active buffer, so subsequent edits form a new undo group separate from what came before.",
            "(buffer-undo-boundary) (buffer-insert \"new group\")",
            "buffer-editing",
        ),
        (
            "undo-available?",
            "(undo-available?)",
            "Whether the active buffer's undo stack has at least one entry to undo.",
            "(when (undo-available?) (run-command \"undo\"))",
            "buffer-editing",
        ),
        (
            "redo-available?",
            "(redo-available?)",
            "Whether the active buffer's redo stack has at least one entry to redo.",
            "(when (redo-available?) (run-command \"redo\"))",
            "buffer-editing",
        ),

        // Commands
        (
            "execute-ex",
            "(execute-ex CMD-STRING)",
            "Run CMD-STRING through the ex-command parser, exactly as if typed after `:` in command mode.",
            "(execute-ex \"w /tmp/backup.txt\")",
            "commands",
        ),
        (
            "exit",
            "(exit CODE)",
            "Request the process exit with status CODE once the current eval/event-loop tick finishes.",
            "(exit 0)",
            "commands",
        ),

        // File I/O
        (
            "write-file",
            "(write-file PATH CONTENT)",
            "Write the string CONTENT to disk at PATH, creating or overwriting the file.",
            "(write-file \"/tmp/notes.txt\" \"hello from Scheme\")",
            "file-io",
        ),

        // Keymaps
        (
            "bind-context-keymap",
            "(bind-context-keymap SELECTOR-TYPE SELECTOR-VALUE KEYMAP)",
            "Route a buffer context to a context keymap, overlaying the modal keymap in the resolution chain. SELECTOR-TYPE is \"kind\" (e.g. \"dashboard\", \"file-tree\") or \"language\" (e.g. \"org\"). Lets a module wire a new buffer kind or shared context (e.g. \"navigation\") without a kernel patch.",
            "(bind-context-keymap \"kind\" \"file-tree\" \"file-tree-nav\")",
            "keymaps",
        ),
        (
            "set-group-name",
            "(set-group-name MAP PREFIX LABEL)",
            "Set the which-key group LABEL shown for key PREFIX in keymap MAP (e.g. so `SPC x` shows \"+experimental\" instead of the fallback \"+...\").",
            "(set-group-name \"leader\" \"x\" \"+experimental\")",
            "keymaps",
        ),

        // Configuration
        (
            "set-buffer-kind-replaceable!",
            "(set-buffer-kind-replaceable! KIND ENABLE)",
            "Mark buffer KIND (e.g. \"dashboard\") as replaceable (ENABLE #t) or not — a replaceable buffer's window is reused by the next `display-buffer` instead of forcing a new split.",
            "(set-buffer-kind-replaceable! \"dashboard\" #t)",
            "configuration",
        ),
        (
            "register-splash-art!",
            "(register-splash-art! NAME ART-STRING)",
            "Register a custom ASCII splash art under NAME, selectable via the `splash_art` option / `:set splash_art NAME`.",
            "(register-splash-art! \"my-art\" \"  /\\\\_/\\\\  \\n ( o.o ) \\n  > ^ <  \")",
            "configuration",
        ),
        (
            "register-splash-art-image!",
            "(register-splash-art-image! NAME IMAGE-PATH)",
            "Register a custom splash image (PNG/JPG/SVG, GUI only — TUI falls back to ASCII art) under NAME. Relative IMAGE-PATH resolves against the calling module's directory.",
            "(register-splash-art-image! \"my-logo\" \"assets/logo.png\")",
            "configuration",
        ),

        // KB authoring
        (
            "kb-add-link!",
            "(kb-add-link! SOURCE-ID TARGET-ID REL-TYPE [KB])",
            "Add a typed link from SOURCE-ID to TARGET-ID with relationship REL-TYPE (e.g. \"references\", \"implements\"). The link is appended to SOURCE-ID's body, as the kb_add_link tool does. Optional KB names the KB holding SOURCE-ID (required when the id exists in several; an unknown or unloaded KB is an error).",
            "(kb-add-link! \"concept:buffer\" \"concept:window\" \"references\")",
            "kb-authoring",
        ),
        (
            "kb-remove-link!",
            "(kb-remove-link! SOURCE-ID TARGET-ID)",
            "Remove the typed link from SOURCE-ID to TARGET-ID (all relationship types between the pair).",
            "(kb-remove-link! \"concept:buffer\" \"concept:window\")",
            "kb-authoring",
        ),
        (
            "kb-add-meta-member!",
            "(kb-add-meta-member! META-ID MEMBER-ID ROLE)",
            "Add MEMBER-ID as a member of meta-node META-ID with the given ROLE (member ordering follows insertion).",
            "(kb-add-meta-member! \"meta:release-checklist\" \"task:write-changelog\" \"item\")",
            "kb-authoring",
        ),
        (
            "kb-remove-meta-member!",
            "(kb-remove-meta-member! META-ID MEMBER-ID)",
            "Remove MEMBER-ID from meta-node META-ID's member list.",
            "(kb-remove-meta-member! \"meta:release-checklist\" \"task:write-changelog\")",
            "kb-authoring",
        ),
        (
            "kb-compose-meta",
            "(kb-compose-meta META-ID)",
            "Recompose meta-node META-ID's body from its current members (call after add/remove-meta-member! to refresh the rendered body).",
            "(kb-compose-meta \"meta:release-checklist\")",
            "kb-authoring",
        ),
        (
            "kb-add-rel-type!",
            "(kb-add-rel-type! NAME LABEL DESCRIPTION INVERSE DIRECTED)",
            "Retired (#1060): it never registered a relation type, and now signals an error saying so. Relation types are declared in a KB's type note (ADR-121).",
            "(kb-add-rel-type! \"blocks\" \"Blocks\" \"This item blocks another\" \"blocked-by\" #t) ; => error: retired",
            "kb-authoring",
        ),
        (
            "kb-set-ai-residency",
            "(kb-set-ai-residency KB-ID POLICY)",
            "Set KB-ID's AI-residency policy (ADR-048): \"open\" (any configured provider may read it) or \"local_models_only\" (restrict AI access to local/Ollama-style models). Use \"primary\" for the primary/local KB.",
            "(kb-set-ai-residency \"primary\" \"local_models_only\")",
            "kb-authoring",
        ),
        (
            "kb-set-role",
            "(kb-set-role NODE-ID ROLE [KB])",
            "Set KB node NODE-ID's molecular-note classification ROLE: \"source\" | \"atom\" | \"molecule\" | \"hub\" (Source→Atom→Molecule→Hub). Optional KB names the KB holding the node (required when the id exists in several; an unknown or unloaded KB is an error).",
            "(kb-set-role \"concept:buffer\" \"hub\")",
            "kb-authoring",
        ),
        (
            "kb-node-properties",
            "(kb-node-properties NODE-ID)",
            "Return KB node NODE-ID's properties (its :PROPERTIES: drawer, without the ID, KIND and ALIASES fields) as an association list of (key . value) strings, sorted by key, or #f when no node has that id. Keys are lower-case, as the store keeps them.",
            "(kb-node-properties \"concept:buffer\")",
            "kb-authoring",
        ),
        (
            "kb-set-node-property!",
            "(kb-set-node-property! NODE-ID KEY VALUE [KB])",
            "Set KB node NODE-ID's property KEY to the string VALUE, or remove it when VALUE is #f. KEY is printable ASCII without blanks or ':' (stored lower-case); ID, KIND, ALIASES, END, PROPERTIES and a key ending in '+' are refused. VALUE is one non-empty line with no blank at either end; role takes source|atom|molecule|hub. A refusal signals at once. Optional KB names the KB holding the node.",
            "(kb-set-node-property! \"concept:buffer\" \"valid-until\" \"2026-12-01\")",
            "kb-authoring",
        ),

        // KB graph (read-only queries)
        (
            "kb-claim-hash",
            "(kb-claim-hash ID)",
            "Return the claim hash and the state hash of KB node ID as an alist (ADR-127). The claim hash moves when the title, tags, text or a claim property changes, and not for timestamps or access stamps; the state hash covers the todo state apart. A missing node is an error.",
            "(cdr (assoc \"claim_hash\" (kb-claim-hash \"concept:buffer\")))",
            "kb-graph",
        ),
        (
            "kb-impact",
            "(kb-impact ID SPEC [MAX-NODES])",
            "Return which nodes rest on KB node ID, following the relations SPEC names (`over REL {, REL} [inverse] [depth N]`), as an alist: `reached` is a vector of alists with `id` and `hops`, and `truncated` says whether a bound was hit. A missing node or a bad SPEC is an error.",
            "(kb-impact \"concept:buffer\" \"over references depth 2\")",
            "kb-graph",
        ),
        (
            "kb-suggestions",
            "(kb-suggestions [CATEGORY [STATUS [LIMIT]]])",
            "Return the primary KB's suggestion queue as an alist, read-only. STATUS defaults to pending and LIMIT to 100 (at most 1000); #f skips an argument. `total` counts the whole queue that matches.",
            "(kb-suggestions #f \"pending\" 20)",
            "kb-graph",
        ),
        (
            "kb-links-from",
            "(kb-links-from ID)",
            "Return outgoing typed links from KB node ID as a list of (target-id rel-type display-label).",
            "(kb-links-from \"concept:buffer\")",
            "kb-graph",
        ),
        (
            "kb-links-to",
            "(kb-links-to ID)",
            "Return incoming typed links to KB node ID as a list of (source-id rel-type display-label).",
            "(kb-links-to \"concept:buffer\")",
            "kb-graph",
        ),
        (
            "kb-links-typed",
            "(kb-links-typed ID REL-TYPE)",
            "Return outgoing links of a specific REL-TYPE from KB node ID as a list of (target-id display-label).",
            "(kb-links-typed \"concept:buffer\" \"references\")",
            "kb-graph",
        ),
        (
            "kb-meta-members",
            "(kb-meta-members ID)",
            "Return meta-node ID's members as a list of (member-id role position).",
            "(kb-meta-members \"meta:release-checklist\")",
            "kb-graph",
        ),
        // KB-link hover preview (Part D of the KB-graph-view plan)
        (
            "kb-preview-show",
            "(kb-preview-show ID)",
            "Show the KB-link hover preview popup for KB node ID, anchored at the current cursor position. Scoped to KB-view-mode buffers; ID does not need to be the target of a link under the cursor.",
            "(kb-preview-show \"concept:buffer\")",
            "kb-preview",
        ),
        (
            "kb-preview-dismiss",
            "(kb-preview-dismiss)",
            "Dismiss the KB-link hover preview popup, if showing.",
            "(kb-preview-dismiss)",
            "kb-preview",
        ),
        (
            "kb-rel-types",
            "(kb-rel-types)",
            "Return the names of all known relationship types (the built-in set; `kb-add-rel-type!` never added any, and is retired, #1060).",
            "(kb-rel-types) ; => (\"references\" \"implements\" \"blocks\" ...)",
            "kb-graph",
        ),
        (
            "kb-get-block",
            "(kb-get-block ID INDEX)",
            "Return the text of block INDEX (0-based) within KB node ID's body, or #f if out of range.",
            "(kb-get-block \"concept:buffer\" 0)",
            "kb-graph",
        ),
        (
            "kb-block-count",
            "(kb-block-count ID)",
            "Return the number of decomposed blocks in KB node ID's body.",
            "(kb-block-count \"concept:buffer\")",
            "kb-graph",
        ),

        // KB sharing / collaboration lifecycle
        (
            "collab-status",
            "(collab-status)",
            "Return the current collaboration state as an alist: status, server address, synced-doc count, peer count.",
            "(collab-status) ; => ((status . \"connected\") (server . \"127.0.0.1:9473\") ...)",
            "kb-sharing",
        ),
        (
            "collab-synced-buffers",
            "(collab-synced-buffers)",
            "Return the names of buffers currently synced via collaboration (optimistically updated as share/join intents drain).",
            "(collab-synced-buffers)",
            "kb-sharing",
        ),
        (
            "collab-confirmed-shares",
            "(collab-confirmed-shares)",
            "Return the doc IDs the collaboration server has confirmed shared/joined (unlike `collab-synced-buffers`, only reflects server-acknowledged state, not optimistic intent).",
            "(collab-confirmed-shares)",
            "kb-sharing",
        ),

        // Testing framework (mae-test.scm) — E2E/CRDT test-harness primitives.
        // Not typically called outside `.scm` test files; see docs/Scheme Testing Framework.
        (
            "gc-stats",
            "(gc-stats)",
            "Return Scheme VM garbage-collector statistics as an alist: eval-count, collections, globals-count, stack-hwm, frame-hwm.",
            "(gc-stats) ; => ((eval-count . 42) (collections . 1) ...)",
            "testing",
        ),
        (
            "feed-keys",
            "(feed-keys KEY-SEQUENCE)",
            "E2E test: feed a raw key sequence (e.g. \"C-; b s\") through the real key handler, exactly as if typed interactively.",
            "(feed-keys \"g g\")",
            "testing",
        ),
        (
            "which-key-open?",
            "(which-key-open?)",
            "E2E test: whether the transient leader keypad / which-key popup is currently active.",
            "(should (which-key-open?))",
            "testing",
        ),
        (
            "which-key-entry-count",
            "(which-key-entry-count)",
            "E2E test: number of which-key entries visible for the current keymap/prefix.",
            "(should (> (which-key-entry-count) 0))",
            "testing",
        ),
        (
            "messages-buffer-text",
            "(messages-buffer-text)",
            "Read the full content of the `*messages*` buffer (the message log), for asserting a status/log message was recorded.",
            "(should-contain (messages-buffer-text) \"Saved\")",
            "testing",
        ),
        (
            "buffer-enable-sync",
            "(buffer-enable-sync CLIENT-ID)",
            "CRDT test: enable yrs sync on the active buffer under CLIENT-ID.",
            "(buffer-enable-sync 1)",
            "testing",
        ),
        (
            "buffer-disable-sync",
            "(buffer-disable-sync)",
            "CRDT test: disable yrs sync on the active buffer.",
            "(buffer-disable-sync)",
            "testing",
        ),
        (
            "buffer-sync-enabled?",
            "(buffer-sync-enabled?)",
            "CRDT test: whether the active buffer currently has sync enabled.",
            "(should (buffer-sync-enabled?))",
            "testing",
        ),
        (
            "buffer-apply-update",
            "(buffer-apply-update BUFFER-NAME UPDATE-BASE64)",
            "CRDT test: apply a base64-encoded yrs update to buffer BUFFER-NAME. Returns #t on success, or an error-message string if the base64 payload is malformed.",
            "(buffer-apply-update \"*scratch*\" encoded-update)",
            "testing",
        ),
        (
            "buffer-load-sync-state",
            "(buffer-load-sync-state STATE-BASE64 CLIENT-ID)",
            "CRDT test: load a full base64-encoded yrs document state into the active buffer under CLIENT-ID, replacing its current sync state.",
            "(buffer-load-sync-state encoded-state 2)",
            "testing",
        ),
        (
            "buffer-encode-state-vector",
            "(buffer-encode-state-vector)",
            "CRDT test: request encoding of the active buffer's yrs state vector; retrieve it via `buffer-get-state-vector`.",
            "(buffer-encode-state-vector) (buffer-get-state-vector)",
            "testing",
        ),
        (
            "buffer-get-state-vector",
            "(buffer-get-state-vector)",
            "CRDT test: retrieve the base64-encoded state vector previously requested via `buffer-encode-state-vector`, or #f if not yet computed.",
            "(buffer-get-state-vector)",
            "testing",
        ),
        (
            "buffer-compute-diff",
            "(buffer-compute-diff REMOTE-STATE-VECTOR-BASE64)",
            "CRDT test: request a diff of the active buffer against a remote peer's base64-encoded state vector; retrieve it via `buffer-get-diff`.",
            "(buffer-compute-diff remote-sv) (buffer-get-diff)",
            "testing",
        ),
        (
            "buffer-get-diff",
            "(buffer-get-diff)",
            "CRDT test: retrieve the base64-encoded diff previously requested via `buffer-compute-diff`, or #f if not yet computed.",
            "(buffer-get-diff)",
            "testing",
        ),
        (
            "buffer-reconcile-to",
            "(buffer-reconcile-to TEXT)",
            "CRDT test: reconcile the active buffer's sync doc to exactly match TEXT via a character-level diff (used to test undo/redo generating CRDT-safe deltas); retrieve the result via `buffer-get-reconcile-result`.",
            "(buffer-reconcile-to \"expected final text\") (buffer-get-reconcile-result)",
            "testing",
        ),
        (
            "buffer-get-reconcile-result",
            "(buffer-get-reconcile-result)",
            "CRDT test: retrieve the result of the last `buffer-reconcile-to` call, or #f if none is pending.",
            "(buffer-get-reconcile-result)",
            "testing",
        ),
        (
            "buffer-pending-updates",
            "(buffer-pending-updates)",
            "CRDT test: number of sync updates accumulated for the active buffer since the last drain.",
            "(should (> (buffer-pending-updates) 0))",
            "testing",
        ),
        (
            "buffer-drain-updates",
            "(buffer-drain-updates)",
            "CRDT test: take (and clear) the active buffer's accumulated base64-encoded sync updates as a list.",
            "(buffer-drain-updates)",
            "testing",
        ),
        (
            "buffer-sync-content",
            "(buffer-sync-content)",
            "CRDT test: the active buffer's sync-doc content (the yrs `YText` mirror), or #f if sync isn't enabled.",
            "(should-equal (buffer-sync-content) (buffer-string))",
            "testing",
        ),
        (
            "buffer-encode-state",
            "(buffer-encode-state)",
            "CRDT test: the active buffer's full yrs document state, base64-encoded, or #f if sync isn't enabled.",
            "(buffer-encode-state)",
            "testing",
        ),

        // --- WS6 cross-surface-parity gap-closing pass: registered but ---
        // --- previously undocumented (found by the new source-text-driven ---
        // --- `every_registered_scheme_fn_has_a_scheme_api_doc` guard, ---
        // --- crates/core/src/kb_seed/scheme_api_registration_tests.rs) ---

        // KB graph queries
        (
            "kb-graph",
            "(kb-graph ID [DEPTH])",
            "BFS neighborhood around a seed node (primary KB only), up to DEPTH hops (default 1, max 3). Returns (root depth nodes edges): each node is (id title kind hop missing?) — title/kind are #f when missing? is #t (a dangling link target); each edge is (src . dst).",
            "(kb-graph \"concept:buffer\" 2)",
            "kb-graph",
        ),
        (
            "kb-neighborhood",
            "(kb-neighborhood ID [DEPTH])",
            "Graph neighborhood around a seed node from the persistent store, up to DEPTH hops (default 2, max 5). Returns (root depth nodes edges): each node is (id . title), each edge is (src dst rel-type). Requires CozoDB backend.",
            "(kb-neighborhood \"concept:buffer\" 2)",
            "kb-graph",
        ),
        (
            "kb-related",
            "(kb-related ID [LIMIT])",
            "Nodes structurally related to ID (primary KB only) — co-citation / bibliographic coupling / shared tags, distinct from lexical KB search. Returns a list of (id title kind score) sorted by relatedness, capped to LIMIT (default 10).",
            "(kb-related \"concept:buffer\" 5)",
            "kb-graph",
        ),
        (
            "kb-shortest-path",
            "(kb-shortest-path FROM TO)",
            "Reachability check between FROM and TO — NOT a real shortest path. A Datalog BFS capped at depth 10; returns (FROM TO) if a path of that length or shorter exists, else '() (empty list). Does not reconstruct intermediate hops. Requires CozoDB backend.",
            "(kb-shortest-path \"concept:buffer\" \"concept:window\")",
            "kb-graph",
        ),

        // KB instance registration
        (
            "kb-register",
            "(kb-register NAME DIR)",
            "Register an external org directory NAME at DIR as a federated KB instance.",
            "(kb-register \"MyDocs\" \"/home/user/docs\")",
            "kb-authoring",
        ),

        // KB export
        (
            "kb-export-subgraph-html",
            "(kb-export-subgraph-html ID PATH [DEPTH] [TRANSLATIONS] [TITLE] [NODE-CAP] [GUIDANCE-IDS] [CHORD-CONFIG] [REQUIRED-TAG])",
            "Export a KB subgraph rooted at ID to a standalone, bilingual (EN/ES) interactive HTML file at PATH — chord-diagram nav, language toggle, theme toggle, browser-history navigation. Queues the request; applied on the next editor tick. The same underlying export the kb_export_subgraph_html MCP tool and :kb-export-html colon-command use.",
            "(kb-export-subgraph-html \"index\" \"/tmp/kb.html\" 2)",
            "kb-export",
        ),

        // Native KB graph view (buffer-driven, mirrors kb_graph_view_* MCP tools)
        (
            "kb-graph-view-open",
            "(kb-graph-view-open [ID] [DEPTH])",
            "Open the native KB graph view, centered on ID (default: whichever KB node the *KB* buffer is currently showing, else the active project's own registered KB instance's default node if one is registered for it, else \"index\"), at DEPTH hops (default: kb_graph_default_depth option). Reuses the existing graph window if already open.",
            "(kb-graph-view-open \"index\" 2)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-close",
            "(kb-graph-view-close)",
            "Close the native KB graph view, if open.",
            "(kb-graph-view-close)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-refresh",
            "(kb-graph-view-refresh)",
            "Refresh the native KB graph view in place (same center node/depth, freshly re-extracted data) if it's open. Never re-splits or steals focus.",
            "(kb-graph-view-refresh)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-set-depth",
            "(kb-graph-view-set-depth N)",
            "Change the native KB graph view's hop radius to N and refresh in place.",
            "(kb-graph-view-set-depth 3)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-navigate",
            "(kb-graph-view-navigate DIR)",
            "Move the native KB graph view's node selection toward DIR (\"up\"/\"down\"/\"left\"/\"right\").",
            "(kb-graph-view-navigate \"down\")",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-select-current",
            "(kb-graph-view-select-current)",
            "Navigate the graph view's captured companion window (the last non-graph window focused) to the currently-selected node's KB buffer.",
            "(kb-graph-view-select-current)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-zoom-to",
            "(kb-graph-view-zoom-to LEVEL)",
            "Set the native KB graph view's zoom to an explicit level (0.1-10.0, clamped) — the AI-appropriate equivalent of the mouse wheel's pixel-focus-based zoom, which has no meaningful non-pointer input.",
            "(kb-graph-view-zoom-to 1.5)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-set-pinned",
            "(kb-graph-view-set-pinned ID PINNED? [X Y])",
            "Pin or unpin a graph node by KB ID — the AI-appropriate equivalent of drag-to-pin, no drag gesture needed. Optionally repositions it to (X Y) in scene coordinates; omit both to leave it wherever it currently is.",
            "(kb-graph-view-set-pinned \"index\" #t 100.0 200.0)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-toggle-overlay",
            "(kb-graph-view-toggle-overlay)",
            "Toggle the native KB graph view between its normal tiled split-window pane and a full-frame modal overlay with a dimmed background. No-op if no graph view is open.",
            "(kb-graph-view-toggle-overlay)",
            "kb-graph-view",
        ),
        (
            "kb-graph-view-state",
            "(kb-graph-view-state)",
            "Structured introspection snapshot of the open native KB graph view: which node is hovered, which is selected, every node currently rendered (the ego-network), and every edge/link shown between them. Returns #f if no graph view is open.",
            "(kb-graph-view-state)",
            "kb-graph-view",
        ),

        // Introspection (procedures, GC)
        (
            "procedure-arity",
            "(procedure-arity PROC)",
            "Return the arity of a procedure as a string.",
            "(procedure-arity car)",
            "introspection",
        ),
        (
            "procedure-documentation",
            "(procedure-documentation PROC)",
            "Return the documentation string of a procedure, or #f if none.",
            "(procedure-documentation car)",
            "introspection",
        ),
        (
            "procedure-name",
            "(procedure-name PROC)",
            "Return the name of a procedure, or #f if anonymous.",
            "(procedure-name car)",
            "introspection",
        ),
        (
            "gc-collect!",
            "(gc-collect!)",
            "Break garbage reference cycles now: a full run of the cycle collector, which also runs automatically. Returns how many cells and vectors it cleared, or #f when it could not finish.",
            "(gc-collect!)",
            "introspection",
        ),

        // Test-runner SharedState introspection (crates/scheme/src/runtime/test_primitives.rs) —
        // used by the Scheme testing framework (scheme/lib/mae-test.scm) and e2e feed-keys tests,
        // not typical AI/user-facing calls, but still part of the same register_fn API surface
        // principle #3 requires every entry to be discoverable from (same registry-driven guard
        // that already covers `should`/`it-test`/etc., which ARE documented here despite being
        // pure-Scheme, not register_fn — see the guard's allowlist for that distinction).
        (
            "test-buffer-string",
            "(test-buffer-string)",
            "Test harness: read the active buffer's text from SharedState.",
            "(should-equal (test-buffer-string) \"hello\")",
            "testing",
        ),
        (
            "test-buffer-text",
            "(test-buffer-text NAME)",
            "Test harness: read the text of buffer NAME (exact or suffix match) from SharedState, or #f if not found.",
            "(test-buffer-text \"*scratch*\")",
            "testing",
        ),
        (
            "test-sync-enabled?",
            "(test-sync-enabled?)",
            "Test harness: whether CRDT sync is enabled on the active buffer, per SharedState.",
            "(should (test-sync-enabled?))",
            "testing",
        ),
        (
            "test-pending-updates",
            "(test-pending-updates)",
            "Test harness: number of pending sync updates recorded in SharedState.",
            "(should (> (test-pending-updates) 0))",
            "testing",
        ),
        (
            "test-sync-content",
            "(test-sync-content)",
            "Test harness: the sync doc's mirrored content from SharedState, or #f if unset.",
            "(test-sync-content)",
            "testing",
        ),
        (
            "test-encode-state",
            "(test-encode-state)",
            "Test harness: the last encoded sync state recorded in SharedState, or #f if unset.",
            "(test-encode-state)",
            "testing",
        ),
        (
            "test-get-buffer-by-name",
            "(test-get-buffer-by-name NAME)",
            "Test harness: look up a buffer's index by exact name from SharedState, or #f if not found.",
            "(test-get-buffer-by-name \"*scratch*\")",
            "testing",
        ),
        (
            "test-get-option",
            "(test-get-option NAME)",
            "Test harness: read an option's current value from SharedState's injected option snapshot, or #f if not found.",
            "(test-get-option \"tab_width\")",
            "testing",
        ),
        (
            "test-region-active?",
            "(test-region-active?)",
            "Test harness: whether a visual-mode selection is active, per SharedState.",
            "(should-not (test-region-active?))",
            "testing",
        ),
        (
            "test-region-start",
            "(test-region-start)",
            "Test harness: the start offset of the active visual selection, per SharedState.",
            "(test-region-start)",
            "testing",
        ),
        (
            "test-region-end",
            "(test-region-end)",
            "Test harness: the end offset of the active visual selection, per SharedState.",
            "(test-region-end)",
            "testing",
        ),
        (
            "test-search-forward",
            "(test-search-forward PATTERN)",
            "Test harness: the character offset of the first match of PATTERN in the active buffer's text, or #f if not found.",
            "(test-search-forward \"hello\")",
            "testing",
        ),
        (
            "test-cursor-row",
            "(test-cursor-row)",
            "Test harness: the active cursor's row (0-indexed), per SharedState.",
            "(should-equal (test-cursor-row) 0)",
            "testing",
        ),
        (
            "test-cursor-col",
            "(test-cursor-col)",
            "Test harness: the active cursor's column (0-indexed), per SharedState.",
            "(should-equal (test-cursor-col) 0)",
            "testing",
        ),
        (
            "test-status-message",
            "(test-status-message)",
            "Test harness: the last status-bar message recorded in SharedState.",
            "(should-contain (test-status-message) \"Saved\")",
            "testing",
        ),

        // --- Principle #3 parity pass: KB CRUD + option persistence ---
        // Closes docs/CROSS_SURFACE_PARITY.md gaps #2 and #3 — capabilities
        // that had Command + MCP surfaces but no Scheme counterpart.
        (
            "kb-search",
            "(kb-search QUERY [SCOPE] [LIMIT])",
            "Search the knowledge base. SCOPE is \"primary\" (default) or \"all\" (primary plus every registered federated instance); LIMIT caps the hits (default 20). Returns a list of (id title kind instance) — instance is #f for a primary-KB hit. Matching and ranking use the same KnowledgeBase::search_ranked the kb_search MCP tool uses: a case-insensitive term/substring search over title and body, with no query-operator syntax, so \"concept:buffer\" and \"kb-sharing\" search for themselves. An empty QUERY lists everything, capped by LIMIT.",
            "(kb-search \"window group\" \"all\" 5)",
            "kb-graph",
        ),
        (
            "kb-get",
            "(kb-get ID)",
            "Fetch one KB node by ID from the primary KB or any registered federated instance. Returns (id title kind body tags), or #f when no node with that id exists. Signals an error if the store itself fails, so a storage failure never reads as \"node absent\". Scheme counterpart of the kb_get MCP tool.",
            "(kb-get \"concept:buffer\")",
            "kb-graph",
        ),
        (
            "kb-create",
            "(kb-create ID TITLE BODY [KIND])",
            "Create a KB node. Signals an error for an empty or already-taken ID. KIND defaults to \"note\". Returns #t once queued; applied on the next editor tick via Editor::kb_create_node — the same method the kb_create MCP tool uses, which enforces seed protection and KB write policy.",
            "(kb-create \"note:standup\" \"Standup\" \"* Notes\" \"note\")",
            "kb-graph",
        ),
        (
            "kb-update",
            "(kb-update ID [TITLE] [BODY] [TAGS])",
            "Update an existing KB node. Omit a field or pass #f to leave it unchanged; TAGS, when given, is a list of strings that replaces the node's tag set. Signals an error if the node does not exist, or if no field was given. Returns #t once queued; applied via Editor::kb_update_node — the same method the kb_update MCP tool uses.",
            "(kb-update \"note:standup\" #f \"* Notes\\n- shipped\" '(\"work\"))",
            "kb-graph",
        ),
        (
            "kb-delete",
            "(kb-delete ID)",
            "Delete a KB node by ID. Signals an error if the node does not exist. Returns #t once queued; applied via Editor::kb_delete_node — the same method the kb_delete MCP tool uses, which refuses to delete a protected seed node.",
            "(kb-delete \"note:standup\")",
            "kb-graph",
        ),
        (
            "set-option-save!",
            "(set-option-save! KEY VALUE)",
            "Set a global editor option AND persist it to ~/.config/mae/init.scm so it survives a restart — the Scheme counterpart of the `:set-save` command and of the set_option MCP tool's persist flag; all three call Editor::set_option then Editor::save_option_to_init. Signals an error for an unknown option name.",
            "(set-option-save! \"theme\" \"dracula\")",
            "options",
        ),

        // --- Principle #3 parity pass: LSP + DAP ---
        // Closes docs/CROSS_SURFACE_PARITY.md headline gap #1. LSP and DAP are
        // asynchronous in MAE, so each primitive takes the shape its backing
        // mae-ai implementation can honestly support — see
        // crates/scheme/src/runtime/lsp_dap.rs's header for the full table.
        (
            "lsp-definition",
            "(lsp-definition [BUFFER-NAME] [LINE] [COL])",
            "Request textDocument/definition (defaults: active buffer, cursor position; LINE/COL 1-indexed). QUEUES the request and returns a request id — a Scheme primitive cannot block for an LSP reply without deadlocking the event loop that delivers it. Read the answer with (lsp-result ID).",
            "(define id (lsp-definition))",
            "lsp",
        ),
        (
            "lsp-references",
            "(lsp-references [BUFFER-NAME] [LINE] [COL])",
            "Request textDocument/references (defaults: active buffer, cursor position). Queues the request and returns a request id; read the answer with (lsp-result ID). CLAUDE.md principle #3's own example.",
            "(define id (lsp-references))",
            "lsp",
        ),
        (
            "lsp-hover",
            "(lsp-hover [BUFFER-NAME] [LINE] [COL])",
            "Request textDocument/hover (defaults: active buffer, cursor position). Queues the request and returns a request id; read the answer with (lsp-result ID).",
            "(define id (lsp-hover \"main.rs\" 42 9))",
            "lsp",
        ),
        (
            "lsp-workspace-symbol",
            "(lsp-workspace-symbol QUERY LANGUAGE-ID)",
            "Request workspace/symbol for QUERY from the LANGUAGE-ID server (both required — a workspace search is not scoped to a buffer, so it cannot infer its server). Queues the request and returns a request id; read the answer with (lsp-result ID).",
            "(define id (lsp-workspace-symbol \"Editor\" \"rust\"))",
            "lsp",
        ),
        (
            "lsp-document-symbols",
            "(lsp-document-symbols [BUFFER-NAME])",
            "Request textDocument/documentSymbol for BUFFER-NAME (default: the active buffer). Queues the request and returns a request id; read the answer with (lsp-result ID).",
            "(define id (lsp-document-symbols))",
            "lsp",
        ),
        (
            "lsp-result",
            "(lsp-result ID)",
            "Read the result of a queued LSP request. Returns the symbol 'pending until the language server replies — poll across editor ticks (a hook, a test step, the REPL), since one eval never returns to the event loop that delivers the reply. Signals an error for an unknown ID and for a request the server failed. The resolved value is the same payload the equivalent MCP tool returns.",
            "(let loop () (let ((r (lsp-result id))) (if (eq? r 'pending) #f r)))",
            "lsp",
        ),
        (
            "lsp-diagnostics",
            "(lsp-diagnostics [SCOPE])",
            "Current LSP diagnostics as structured data — the same payload the lsp_diagnostics MCP tool returns (\"scope\", \"counts\", \"files\"). SCOPE is \"buffer\" (default) or \"all\". Answers synchronously: diagnostics are pushed by the server and already held in editor state, so unlike the other lsp-* primitives there is nothing to wait for.",
            "(lsp-diagnostics \"all\")",
            "lsp",
        ),
        (
            "dap-start",
            "(dap-start ADAPTER PROGRAM [ARGS] [STOP-ON-ENTRY])",
            "Launch a debug session. ADAPTER is \"lldb\", \"debugpy\" or \"codelldb\"; ARGS is an optional list of program arguments. Queues the launch (the adapter starts asynchronously) and returns #t — poll (debug-state) on a later tick to see the session come up.",
            "(dap-start \"lldb\" \"./target/debug/mae\" '(\"--headless\"))",
            "dap",
        ),
        (
            "dap-set-breakpoint",
            "(dap-set-breakpoint SOURCE LINE [CONDITION])",
            "Set a breakpoint at SOURCE:LINE (1-indexed), optionally guarded by an adapter-evaluated CONDITION. Idempotent. Returns #t once queued; read the resulting breakpoint set back from (debug-state)'s \"breakpoints\" field.",
            "(dap-set-breakpoint \"src/main.rs\" 42)",
            "dap",
        ),
        (
            "dap-continue",
            "(dap-continue)",
            "Resume execution on the active thread. Signals an error if no debug session is active. Returns #t once queued; poll (debug-state) for the next stop — the debuggee runs asynchronously.",
            "(dap-continue)",
            "dap",
        ),
        (
            "dap-step-over",
            "(dap-step-over)",
            "Step over the current line. Signals an error if no debug session is active. Returns #t once queued; poll (debug-state) for the new stop.",
            "(dap-step-over)",
            "dap",
        ),
        (
            "dap-step-into",
            "(dap-step-into)",
            "Step into the call on the current line. Signals an error if no debug session is active. Returns #t once queued; poll (debug-state) for the new stop.",
            "(dap-step-into)",
            "dap",
        ),
        (
            "dap-step-out",
            "(dap-step-out)",
            "Step out of the current frame. Signals an error if no debug session is active. Returns #t once queued; poll (debug-state) for the new stop.",
            "(dap-step-out)",
            "dap",
        ),
        (
            "dap-inspect-variable",
            "(dap-inspect-variable NAME [SCOPE])",
            "Look up debug variable NAME across the active stop's scopes, optionally restricted to SCOPE (\"Locals\", \"Globals\", …). Returns an alist with \"name\", \"value\", \"type\", \"scope\" and \"variables_reference\" — the same payload the dap_inspect_variable MCP tool returns. Signals an error if no session is active or nothing matches. CLAUDE.md principle #3's own example.",
            "(dap-inspect-variable \"count\")",
            "dap",
        ),
        (
            "debug-state",
            "(debug-state)",
            "Structured snapshot of the active debug session — the same payload the debug_state MCP tool returns (\"threads\", \"frames\", \"breakpoints\", \"variables\" by scope), or #f when no session is active. This is the reader for every dap-* action primitive.",
            "(debug-state)",
            "dap",
        ),
    ];

/// Discoverability aliases for a handful of `scheme:<name>` nodes whose
/// canonical name uses jargon a user wouldn't naturally search for (#67) —
/// deliberately a small side-table, not a 6th `SCHEME_API_FUNCTIONS` tuple
/// field, so adding an alias never requires touching the other 150+
/// entries that don't need one.
const SCHEME_API_ALIASES: &[(&str, &[&str])] = &[(
    "set-display-rule!",
    &[
        "window-placement",
        "split-vs-replace",
        "take-over-window",
        "replace-focused",
        "fullscreen-buffer",
        "dont-split",
        "no-split",
        "maximize-on-open",
        "where-buffers-open",
        "shell-window",
        "agent-window",
    ],
)];

/// Install `scheme:<name>` nodes for all Scheme API functions and variables.
pub(super) fn install_scheme_nodes(kb: &mut KnowledgeBase) {
    // Each entry: (name, signature, doc, example, category)
    let functions = SCHEME_API_FUNCTIONS;

    // Variables (injected from editor state before each eval)
    let variables: &[(&str, &str, &str)] = &[
        ("*buffer-name*", "string", "Name of the active buffer."),
        (
            "*buffer-modified?*",
            "boolean",
            "Whether the active buffer has unsaved changes.",
        ),
        (
            "*buffer-line-count*",
            "integer",
            "Number of lines in the active buffer.",
        ),
        (
            "*buffer-char-count*",
            "integer",
            "Total characters in the active buffer.",
        ),
        (
            "*buffer-text*",
            "string",
            "Full text content of the active buffer.",
        ),
        ("*buffer-count*", "integer", "Number of open buffers."),
        (
            "*buffer-list*",
            "list of (index name kind modified?)",
            "Information about all open buffers.",
        ),
        (
            "*buffer-language*",
            "string",
            "Detected language of the active buffer (e.g. \"rust\", \"text\").",
        ),
        (
            "*buffer-file-path*",
            "string",
            "File path of the active buffer, or empty if unsaved.",
        ),
        ("*cursor-row*", "integer", "Current cursor row (0-indexed)."),
        (
            "*cursor-col*",
            "integer",
            "Current cursor column (0-indexed).",
        ),
        (
            "*mode*",
            "string",
            "Current editor mode (\"normal\", \"insert\", \"visual\", etc).",
        ),
        ("*window-count*", "integer", "Number of open windows."),
        (
            "*window-list*",
            "list of (id buffer-idx cursor-row cursor-col)",
            "Information about all windows.",
        ),
        (
            "*shell-buffers*",
            "list of integers",
            "Buffer indices that are shell terminals.",
        ),
        (
            "*option-list*",
            "list of (name kind default doc)",
            "All registered editor options.",
        ),
        (
            "*command-list*",
            "list of (name doc source)",
            "All registered commands.",
        ),
        ("*keymap-list*", "list of strings", "Names of all keymaps."),
    ];

    for &(name, sig, doc, example, category) in functions {
        let body = format!(
            "** Signature\n```scheme\n{sig}\n```\n\n\
             {doc}\n\n\
             ## Example\n```scheme\n{example}\n```\n\n\
             **Category:** {category}\n\n\
             See also: [[concept:scheme-api]], [[index]]"
        );
        let id = format!("scheme:{}", name);
        let title = format!("Scheme: {}", name);
        let mut node =
            Node::new(id, title, NodeKind::SchemeApi, body).with_tags(["scheme", "api", category]);
        if let Some((_, aliases)) = SCHEME_API_ALIASES.iter().find(|(n, _)| *n == name) {
            node = node.with_aliases(aliases.iter().copied());
        }
        kb.insert(node);
    }

    for &(name, typ, doc) in variables {
        let body = format!(
            "**Type:** {typ}\n\n\
             {doc}\n\n\
             This is a read-only variable injected from editor state before each Scheme evaluation. \
             Access it directly by name in your Scheme code.\n\n\
             ## Example\n```scheme\n(message (string-append \"Buffer: \" {name}))\n```\n\n\
             See also: [[concept:scheme-api]], [[index]]"
        );
        let id = format!("scheme:{}", name);
        let title = format!("Scheme: {}", name);
        kb.insert(
            Node::new(id, title, NodeKind::SchemeApi, body)
                .with_tags(["scheme", "api", "variable"]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Principle #3 (peer parity): every KB-sharing / collab / identity action
    /// must be documented as a `scheme:<name>` help node so the human, the AI
    /// peer, and Scheme scripts all discover the same surface. This guard fails
    /// if a new action lands on the command/MCP surfaces without a Scheme doc
    /// node (the historical parity regression — dispatch-only, invisible to
    /// `:help scheme:*`). The matching command-surface guard lives in
    /// `commands.rs::with_builtins_has_kb_sharing_commands`.
    #[test]
    fn kb_sharing_actions_have_scheme_api_docs() {
        let documented: std::collections::HashSet<&str> =
            SCHEME_API_FUNCTIONS.iter().map(|e| e.0).collect();
        let required = [
            "kb-share",
            "kb-join",
            "kb-leave",
            "kb-share-p2p",
            "kb-join-ticket",
            "kb-join-p2p",
            "kb-set-encryption",
            "kb-add-member",
            "kb-remove-member",
            "kb-block-member",
            "kb-unblock-member",
            "kb-approve",
            "kb-set-policy",
            "kb-pending",
            "kb-list-remote",
            "kb-sharing-status",
            "collab-rotate-identity",
            "collab-register-recovery-key",
            "collab-recover-identity",
            "collab-connect",
            "collab-disconnect",
            "collab-doctor",
            "collab-list",
            "collab-discover",
        ];
        let missing: Vec<&str> = required
            .iter()
            .copied()
            .filter(|a| !documented.contains(a))
            .collect();
        assert!(
            missing.is_empty(),
            "KB-sharing/collab actions missing a scheme:<name> doc node (principle #3 parity): {missing:?}"
        );
    }

    /// Guard the doc table itself stays well-formed: no duplicate names, and
    /// every entry has a non-empty signature/doc/example (a doc node with an
    /// empty body is worse than none — it reads as "documented" while helping
    /// nobody).
    #[test]
    fn scheme_api_entries_are_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for &(name, sig, doc, example, category) in SCHEME_API_FUNCTIONS {
            assert!(seen.insert(name), "duplicate scheme_api entry: {name}");
            assert!(!name.is_empty(), "empty name");
            assert!(!sig.is_empty(), "empty signature for {name}");
            assert!(!doc.is_empty(), "empty doc for {name}");
            assert!(!example.is_empty(), "empty example for {name}");
            assert!(!category.is_empty(), "empty category for {name}");
        }
    }

    // === Registration-parity guard (WS6 cross-surface-parity) ===
    //
    // Registry-driven guard tying `SCHEME_API_FUNCTIONS` to the actual Scheme
    // primitives `mae-scheme` registers via `Vm::register_fn` (+ the one
    // `register_collab_command_prim!` macro wrapper) — CLAUDE.md principle #3
    // ("The AI is a peer... same API surface for human and AI"). Before this
    // guard landed, the doc table could (and did — WS6 cross-surface-parity
    // audit, confirmed 35 undocumented primitives, since closed by the
    // "gap-closing pass" block above in `SCHEME_API_FUNCTIONS` itself) drift
    // silently behind what actually ships: nothing enforced that a new
    // `register_fn` call site also got a `scheme:<name>` KB node, so
    // `:help scheme:*` / `kb_search`/`kb_get` (the discovery surface both the
    // human and the AI peer use) could simply never mention it. Mirrors
    // `option_tests.rs`'s `every_registered_option_is_reachable_via_get_option`
    // and `dispatch_contract_tests.rs`'s `schema_impl_params_agree` pattern.
    //
    // Approach (static, source-text based — like `dispatch_contract_tests.rs`):
    // `mae-core` cannot depend on `mae-scheme` (the reverse dependency already
    // exists: `mae-scheme` depends on `mae-core`), so this reads the actual
    // `crates/scheme/src/runtime/*.rs` + `crates/scheme/src/introspect.rs`
    // source text at compile time via `include_str!` and extracts every
    // `register_fn("name", ...)` / `register_collab_command_prim!("name", ...)`
    // call site — deliberately NOT pinned to `register_fn`'s exact argument
    // list, since that signature is under active change in a concurrent
    // worktree. This only reads source text; it adds no crate dependency edge.
    //
    // What this does NOT cover:
    // - `crates/scheme/src/stdlib/*.rs`, `crates/scheme/src/vm.rs`, and
    //   `crates/scheme-extra` are deliberately excluded. The stdlib/vm files
    //   are R7RS-small language-core builtins (`car`, `+`, string/char/vector
    //   procedures) — the host language, not MAE's editor API; they get R7RS's
    //   own reference docs, not `scheme:*` KB nodes. `scheme-extra` is a
    //   separate, opt-in extension-point crate (#521) whose only current
    //   primitive (`extra-kernel-crate-test-primitive`) is a validation-only
    //   proof that the extension point works, not user-facing editor API.
    // - A handful of `SCHEME_API_FUNCTIONS` entries document pure-Scheme
    //   library functions defined in `scheme/lib/mae-test.scm` (the BDD test
    //   framework: `describe-group`, `it-test`, `should`, etc.) — never
    //   `register_fn`-registered, so they're expected to be "documented but no
    //   matching call site"; see `PURE_SCHEME_LIBRARY_FNS`.
    // - Source-text heuristic, not a real parser: a stray unbalanced quote in a
    //   string/comment near a registration call site could misparse. None do
    //   today; a false result here is a prompt to look at the offending file,
    //   not to loosen the check.

    /// Editor-facing Scheme runtime source files that register primitives
    /// meant for `SCHEME_API_FUNCTIONS` documentation. See the module-level
    /// comment above for what's deliberately excluded and why.
    const RUNTIME_SOURCES: &[(&str, &str)] = &[
        (
            "scheme/runtime/editor_ops.rs",
            include_str!("../../../scheme/src/runtime/editor_ops.rs"),
        ),
        (
            "scheme/runtime/io_packages.rs",
            include_str!("../../../scheme/src/runtime/io_packages.rs"),
        ),
        (
            "scheme/runtime/kb_crud.rs",
            include_str!("../../../scheme/src/runtime/kb_crud.rs"),
        ),
        (
            "scheme/runtime/kb_export.rs",
            include_str!("../../../scheme/src/runtime/kb_export.rs"),
        ),
        (
            "scheme/runtime/kb_graph_view.rs",
            include_str!("../../../scheme/src/runtime/kb_graph_view.rs"),
        ),
        (
            "scheme/runtime/kb_preview.rs",
            include_str!("../../../scheme/src/runtime/kb_preview.rs"),
        ),
        (
            "scheme/runtime/kb_primitives.rs",
            include_str!("../../../scheme/src/runtime/kb_primitives.rs"),
        ),
        (
            "scheme/runtime/kb_propagation.rs",
            include_str!("../../../scheme/src/runtime/kb_propagation.rs"),
        ),
        (
            "scheme/runtime/kb_propagation_tests.rs",
            include_str!("../../../scheme/src/runtime/kb_propagation_tests.rs"),
        ),
        (
            "scheme/runtime/kb_queries.rs",
            include_str!("../../../scheme/src/runtime/kb_queries.rs"),
        ),
        (
            "scheme/runtime/keybindings.rs",
            include_str!("../../../scheme/src/runtime/keybindings.rs"),
        ),
        (
            "scheme/runtime/lsp_dap.rs",
            include_str!("../../../scheme/src/runtime/lsp_dap.rs"),
        ),
        (
            "scheme/runtime/misc_primitives.rs",
            include_str!("../../../scheme/src/runtime/misc_primitives.rs"),
        ),
        (
            "scheme/runtime/io_files.rs",
            include_str!("../../../scheme/src/runtime/io_files.rs"),
        ),
        (
            "scheme/runtime/io_files_tests.rs",
            include_str!("../../../scheme/src/runtime/io_files_tests.rs"),
        ),
        (
            "scheme/runtime/regex_prims.rs",
            include_str!("../../../scheme/src/runtime/regex_prims.rs"),
        ),
        (
            "scheme/runtime/regex_prims_tests.rs",
            include_str!("../../../scheme/src/runtime/regex_prims_tests.rs"),
        ),
        (
            "scheme/runtime/evidence_prims.rs",
            include_str!("../../../scheme/src/runtime/evidence_prims.rs"),
        ),
        (
            "scheme/runtime/evidence_prims_tests.rs",
            include_str!("../../../scheme/src/runtime/evidence_prims_tests.rs"),
        ),
        (
            "scheme/runtime/iso_dates.rs",
            include_str!("../../../scheme/src/runtime/iso_dates.rs"),
        ),
        (
            "scheme/runtime/iso_dates_tests.rs",
            include_str!("../../../scheme/src/runtime/iso_dates_tests.rs"),
        ),
        (
            "scheme/runtime/org_tables.rs",
            include_str!("../../../scheme/src/runtime/org_tables.rs"),
        ),
        (
            "scheme/runtime/org_tables_tests.rs",
            include_str!("../../../scheme/src/runtime/org_tables_tests.rs"),
        ),
        (
            "scheme/runtime/process_run.rs",
            include_str!("../../../scheme/src/runtime/process_run.rs"),
        ),
        (
            "scheme/runtime/process_run_tests.rs",
            include_str!("../../../scheme/src/runtime/process_run_tests.rs"),
        ),
        (
            "scheme/runtime/shell_agenda.rs",
            include_str!("../../../scheme/src/runtime/shell_agenda.rs"),
        ),
        (
            "scheme/runtime/state_sync_apply.rs",
            include_str!("../../../scheme/src/runtime/state_sync_apply.rs"),
        ),
        (
            "scheme/runtime/state_sync_apply2.rs",
            include_str!("../../../scheme/src/runtime/state_sync_apply2.rs"),
        ),
        (
            "scheme/runtime/state_sync_apply2.rs",
            include_str!("../../../scheme/src/runtime/state_sync_apply2.rs"),
        ),
        (
            "scheme/runtime/state_sync_inject.rs",
            include_str!("../../../scheme/src/runtime/state_sync_inject.rs"),
        ),
        (
            "scheme/runtime/state_sync_inject_kb.rs",
            include_str!("../../../scheme/src/runtime/state_sync_inject_kb.rs"),
        ),
        (
            "scheme/runtime/test_primitives.rs",
            include_str!("../../../scheme/src/runtime/test_primitives.rs"),
        ),
        (
            "scheme/introspect.rs",
            include_str!("../../../scheme/src/introspect.rs"),
        ),
    ];

    /// Call-site prefixes that register a Scheme-callable primitive by name.
    /// `register_fn(` is the real `Vm` method (signature deliberately not
    /// pinned here — see module doc above). `register_collab_command_prim!(`
    /// is the one local macro wrapper in `kb_primitives.rs` that also ends in
    /// a `vm.register_fn($name, ...)` call, but with `$name` (a macro
    /// variable, not a string literal) at its own *definition* site — so
    /// `extract_registered_names` naturally skips that definition (no leading
    /// `"`) and only picks up names at the macro's *invocation* sites, which
    /// do start with a literal.
    /// `lsp_positional_prim!(` / `dap_step_prim!(` are the two local macro
    /// wrappers in `runtime/lsp_dap.rs`, shaped exactly like
    /// `register_collab_command_prim!` and listed here for the same reason:
    /// their *definition* passes `$name` (no leading `"`) so it is skipped,
    /// while their invocation sites carry the literal primitive name.
    ///
    /// @ai-caution: [architecture-debt] A macro that wraps `register_fn` and
    /// is NOT listed here makes every primitive it registers invisible to the
    /// doc-parity guard below. If you add one, add its `name!(` prefix here.
    const REGISTRATION_PREFIXES: &[&str] = &[
        "register_fn(",
        "register_collab_command_prim!(",
        "lsp_positional_prim!(",
        "dap_step_prim!(",
    ];

    /// Extract every `<prefix>"name"` call site's `name` from `src`, for each
    /// prefix in `REGISTRATION_PREFIXES`. Loose by design: this only requires
    /// the first non-whitespace token after the call-site prefix to be a
    /// string literal, then reads up to the next `"` — no assumption about
    /// how many further arguments follow or in what form.
    fn extract_registered_names(src: &str) -> Vec<String> {
        let mut names = Vec::new();
        for prefix in REGISTRATION_PREFIXES {
            let mut search_from = 0usize;
            while let Some(rel) = src[search_from..].find(prefix) {
                let after_prefix = search_from + rel + prefix.len();
                let rest = &src[after_prefix..];
                let trimmed = rest.trim_start();
                if let Some(quoted) = trimmed.strip_prefix('"') {
                    if let Some(end) = quoted.find('"') {
                        names.push(quoted[..end].to_string());
                    }
                }
                search_from = after_prefix;
            }
        }
        names
    }

    /// Stdlib files whose registrations may back a `scheme:*` doc entry, read
    /// only by the doc→registration direction. `string-split`, `string-join`,
    /// `string-trim`, `string-upcase` and `string-downcase` were registered
    /// twice, in the runtime and in `stdlib/string.rs`; the runtime's copies
    /// shadowed the stdlib's and were removed, so their documented home is
    /// now the stdlib. The other direction (registered ⇒ documented) still
    /// reads `RUNTIME_SOURCES` alone: most stdlib functions are R7RS's, with
    /// no `scheme:*` node.
    const DOCUMENTED_STDLIB_SOURCES: &[(&str, &str)] = &[(
        "scheme/stdlib/string.rs",
        include_str!("../../../scheme/src/stdlib/string.rs"),
    )];

    /// `SCHEME_API_FUNCTIONS` entries that document a pure-Scheme library
    /// function (defined in `scheme/lib/mae-test.scm`, the BDD test
    /// framework) rather than a native `register_fn`/
    /// `register_collab_command_prim!` primitive. These are correctly
    /// documented and correctly absent from `RUNTIME_SOURCES` — a narrow,
    /// named allowlist (not a wildcard skip), so a genuinely new
    /// undocumented-registration gap can't hide behind it.
    const PURE_SCHEME_LIBRARY_FNS: &[&str] = &[
        "describe-group",
        "it-test",
        "should",
        "should-not",
        "should-equal",
        "should-contain",
        "should-error",
        "should-match",
        "before-each",
        "after-each",
        "wait-until",
    ];

    /// Ratchet for confirmed doc gaps not yet closed. MUST be empty on this
    /// branch — the WS6 pass that added this guard also closed the real gap
    /// it found (35 registered-but-undocumented primitives, see the
    /// "gap-closing pass" block in `SCHEME_API_FUNCTIONS` above) rather than
    /// allowlisting it. Kept as a named ratchet (not deleted outright) so a
    /// *future* regression has a documented place to land instead of
    /// silently weakening the assertion below; per `docs/AUDIT_BASELINE.json`
    /// convention, any future addition here must cite the count and a
    /// tracking issue, and must only shrink over time.
    const KNOWN_UNDOCUMENTED_REGISTRATIONS: &[&str] = &[];

    /// `RUNTIME_SOURCES` is hand-maintained, because `include_str!` cannot
    /// glob a directory. That makes "add a new `crates/scheme/src/runtime/`
    /// module" a silent way *around* the guard below: its registrations would
    /// never be scanned, so its primitives could ship undocumented and the
    /// doc-gap assertion would still read zero. This closes that door by
    /// listing the directory at test time and requiring every `.rs` file in
    /// it to appear in `RUNTIME_SOURCES` — including files that register
    /// nothing today, since "registers nothing" is a property that changes
    /// without anyone revisiting this list.
    ///
    /// @ai-caution: [architecture-debt] If you add a file under
    /// `crates/scheme/src/runtime/`, add it to `RUNTIME_SOURCES` too. This
    /// test will tell you; do not satisfy it by skipping the file.
    #[test]
    fn runtime_sources_covers_every_runtime_module() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scheme/src/runtime");
        let listed: std::collections::BTreeSet<String> = RUNTIME_SOURCES
            .iter()
            .filter_map(|(p, _)| p.strip_prefix("scheme/runtime/"))
            .map(|p| p.to_string())
            .collect();

        let mut on_disk: Vec<String> = Vec::new();
        for entry in
            std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()))
        {
            let entry = entry.expect("readable dir entry");
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".rs") {
                on_disk.push(name);
            }
        }
        on_disk.sort();
        assert!(
            !on_disk.is_empty(),
            "sanity check: {} yielded no .rs files",
            dir.display()
        );

        let missing: Vec<&String> = on_disk.iter().filter(|n| !listed.contains(*n)).collect();
        assert!(
            missing.is_empty(),
            "{} Scheme runtime module(s) exist on disk but are absent from RUNTIME_SOURCES, so \
             any primitive they register escapes the doc-parity guard entirely: {:?}",
            missing.len(),
            missing
        );

        let stale: Vec<&String> = listed.iter().filter(|n| !on_disk.contains(n)).collect();
        assert!(
            stale.is_empty(),
            "RUNTIME_SOURCES lists module(s) that no longer exist: {stale:?}"
        );
    }

    /// The primary guard (the WS6 deliverable): every Scheme-callable editor
    /// primitive `mae-scheme` actually registers must have a `scheme:<name>`
    /// doc entry in `SCHEME_API_FUNCTIONS`. Run with `cargo test -p mae-core
    /// every_registered_scheme_fn_has_a_scheme_api_doc -- --nocapture` to see
    /// the current gap (expect 0 on this branch; delete an entry from
    /// `SCHEME_API_FUNCTIONS` above to see this test catch it).
    #[test]
    fn every_registered_scheme_fn_has_a_scheme_api_doc() {
        let documented: std::collections::BTreeSet<&str> =
            SCHEME_API_FUNCTIONS.iter().map(|e| e.0).collect();

        let mut registered: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (_path, src) in RUNTIME_SOURCES {
            for name in extract_registered_names(src) {
                registered.insert(name);
            }
        }

        assert!(
            registered.len() > 150,
            "sanity check: expected RUNTIME_SOURCES to yield >150 registered primitives, got {} \
             — the source-text scan or RUNTIME_SOURCES file list likely drifted",
            registered.len()
        );

        let mut undocumented: Vec<String> = registered
            .iter()
            .filter(|name| {
                !documented.contains(name.as_str())
                    && !KNOWN_UNDOCUMENTED_REGISTRATIONS.contains(&name.as_str())
            })
            .cloned()
            .collect();
        undocumented.sort();

        assert!(
            undocumented.is_empty(),
            "{} Scheme primitive(s) are registered via register_fn/register_collab_command_prim! \
             but have no `scheme:<name>` KB doc entry in SCHEME_API_FUNCTIONS (principle #3 — the \
             AI/human discovery surface must match what's actually callable): {:?}",
            undocumented.len(),
            undocumented
        );

        // A ratchet should only ever shrink. If an allowlisted name is now
        // documented, the entry is stale and must be removed so the ratchet
        // keeps tracking the *real*, current gap.
        let stale_allowlist: Vec<&str> = KNOWN_UNDOCUMENTED_REGISTRATIONS
            .iter()
            .filter(|n| documented.contains(*n))
            .copied()
            .collect();
        assert!(
            stale_allowlist.is_empty(),
            "KNOWN_UNDOCUMENTED_REGISTRATIONS lists name(s) that are now documented — remove \
             them from the ratchet: {stale_allowlist:?}"
        );
    }

    /// The complementary direction: every `SCHEME_API_FUNCTIONS` entry should
    /// correspond to a real `register_fn`/`register_collab_command_prim!`
    /// call site — a doc entry for a primitive that was renamed or removed is
    /// a stale doc, not a harmless extra. `PURE_SCHEME_LIBRARY_FNS` is the
    /// sole, named exception (see its doc comment above).
    #[test]
    fn every_scheme_api_doc_corresponds_to_a_real_registration_or_library_fn() {
        let mut registered: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (_path, src) in RUNTIME_SOURCES.iter().chain(DOCUMENTED_STDLIB_SOURCES) {
            for name in extract_registered_names(src) {
                registered.insert(name);
            }
        }

        let stale: Vec<&str> = SCHEME_API_FUNCTIONS
            .iter()
            .map(|e| e.0)
            .filter(|name| !registered.contains(*name) && !PURE_SCHEME_LIBRARY_FNS.contains(name))
            .collect();

        assert!(
            stale.is_empty(),
            "scheme:<name> doc entries with no matching register_fn/register_collab_command_prim! \
             call site AND not in PURE_SCHEME_LIBRARY_FNS — either the primitive was \
             renamed/removed (update or delete the doc entry) or it's a genuine pure-Scheme \
             library function that belongs in PURE_SCHEME_LIBRARY_FNS: {stale:?}"
        );
    }
}

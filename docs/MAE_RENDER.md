# mae-render: rendering a document to PDF

`mae-render` renders one revision's HTML to PDF through pandoc and xelatex, inside an
operating-system sandbox, styled only by configuration. The design and its reasons are in
[ADR-126](adr/126-pdf-rendering.md). This page is the operator's: the command, the configuration,
and what to measure for an image.

## The command

```sh
mae-render --config /etc/mae/export.toml [--attachments DIR] [--work DIR] \
    < doc.html 3< meta.json 4> result.json > doc.pdf
```

**Inputs:**
- **stdin:** the HTML of a frozen revision, as mae-org renders it.
- **fd 3:** the document's metadata, as JSON. It is document content, so it never goes in argv.

  ```json
  {"title": "…", "fields": {"code": "…"}, "copy": "uncontrolled", "language": "en",
   "epoch": 1765670400, "profile": "a4"}
  ```

  - `copy` is `uncontrolled`, `for-signature` or `draft`.
  - `language` is one of en, es, ca, fr, de, it, pt.
  - `epoch` is the revision's frozen time, in seconds.
  - `profile` is optional; without it, the default profile is used.
- **`--attachments`:** a directory of the revision's attachments, each named by its SHA-256. An
  `<img>` whose source ends in one of those hashes prints that file. Any other source is refused.
- **`--work`:** where job directories are made (default: the temporary directory). Each job is
  removed when it ends. Put it on a filesystem whose size bounds what renders may write: the file
  limit bounds each file an engine writes, not their total.

**Outputs, by exit status:**

| exit | stdout | fd 4 |
|---|---|---|
| 0 | the whole PDF, written only once complete | `{"fingerprint", "engine_versions", "sandbox", "bytes"}` |
| 2 | nothing | `{"refusals": [{"kind": …}, …]}`: the document's defects, for its author |
| 3 | nothing | `{"failure": {"kind": …}}`: the operator's side |

All engine output goes to stderr.

**Refusals (exit 2):**
- `overfull {line, pt}`
- `placeholder {text}`
- `empty_link`
- `image {src}`
- `html_too_large`, `attachments_too_large`, `pdf_too_large`, each with `{bytes, max}`

**Failures (exit 3):**
- `config {message}`
- `pin_mismatch {path}`
- `no_sandbox {message}`
- `limit {what}`
- `engine {program, status}`
- `hyphenation {language, found}`

The kinds are a closed set. A client translates them; it never shows them raw.

An engine that fails on a document is `engine`, the operator's, not a refusal. pandoc writes
the LaTeX from escaped text, so a TeX error means the template, the style or the engines are at
fault until shown otherwise. The command fails closed rather than guess who to blame.

**The fingerprint** is a SHA-256 over:
- the HTML and the metadata;
- the profile's pinned hashes and page settings;
- the attachments' hashes;
- the engine versions.

The same fingerprint means the same input, so the same bytes.

## The configuration

```toml
default_profile = "a4"

[sandbox]
# Readable and executable by the engines: nothing else is. Measure it for the image (below).
read_only = ["/usr", "/var/lib/texmf", "/etc/fonts", "/etc/texlive", "/etc/paperspecs"]
cpu_seconds = 120        # per engine process
wall_seconds = 180       # the whole render
max_file_bytes = 536870912
path = "/usr/local/bin:/usr/bin:/bin"

[profiles.a4]
engine = "tex"           # the only engine (ADR-126 D9); the default
template = { path = "/srv/export/template.latex", sha256 = "…" }
style    = { path = "/srv/export/house-style.sty", sha256 = "…" }
fonts    = { dir = "/srv/export/fonts", manifest_sha256 = "…" }
size = "11pt"
geometry = "a4paper,margin=2cm"
max_overfull_pt = 3.0

[profiles.a4.furniture]
header_left = "{code} · rev. {revision}"
footer_left = { uncontrolled = "Uncontrolled copy", draft = "Draft" }
draft_mark = { en = "DRAFT", es = "BORRADOR" }

[profiles.a4.limits]
max_html_bytes = 10485760
max_attachments_bytes = 104857600
max_pdf_bytes = 104857600
```

**The defaults.** MAE ships a generic template and style in `assets/render/`:
`template.latex` and `mae-default.sty`. They carry no organisation's identity. The template
defines everything pandoc emits, and a test renders it with an empty style. Its fonts directory
must hold `DejaVuSans.ttf` and `NotoSansMono-Regular.ttf`. A deployment pins its own copies of
these files, or its own files, by hash.

**Pins:**
- A file whose hash differs is not used: the render fails with `pin_mismatch`.
- The fonts directory must hold exactly the files its `SHA256SUMS` lists (in `sha256sum` form, flat
  names). The profile pins the hash of that manifest.

**The template's contract:**
- It receives the document only as metadata: `title`, `header-left`, `header-right`, `footer-left`
  and `draft-mark`.
- It receives checked configuration as variables: `fonts`, `style`, `size`, `geometry`,
  `language` (babel's name) and `draft`.
- It must load babel with the language and print the hyphenation marker:

  ```latex
  \usepackage[shorthands=off,$language$,provide=*]{babel}
  \makeatletter
  \typeout{mae-render-hyphenation:\ifnum\language=\l@english english\else own\fi}
  \makeatother
  ```

  Without the marker, or with English rules for another language, the render fails. Under
  `provide=*`, babel falls back to English rules silently when a language's patterns are missing.
- pandoc substitutes template variables inside LaTeX comments too, so a comment must not name one in
  template syntax.
- pandoc writes tables with `longtable`, images with `\pandocbounded` and lists with `\tightlist`.
  The template must load or define them.

## The sandbox

`mae-render` applies the sandbox to itself; it needs no privilege and no namespace:
- `no_new_privs`;
- **Landlock:** the `read_only` paths and the profile's fonts readable, the job writable, nothing
  else. TCP and abstract-socket scoping are added where the kernel's ABI has them.
- **seccomp:** `socket`, `socketpair` and io_uring refused for every family, and every x32 system
  call. `setsid` and `setpgid` are refused too, so no engine process leaves the render's process
  group, which is killed whole when the render ends. `ptrace` and `process_vm_readv`/`writev` are
  refused, and the child is not dumpable, so no engine can rewrite the child's verdict;
- CPU, file-size and core limits.

Engine code is assumed hostile. In the parent, which runs unconfined, that means:
- the only engine output it reads is the PDF, opened without following a link, and only as a
  regular file with a single link, no larger than the profile's limit;
- the child's verdict is written through a descriptor opened before the sandbox, to a file outside
  the engines' reach, and is believed only when the child exited by itself;
- every descriptor beyond the standard three is closed before the child does anything, and a
  descriptor that cannot be closed fails the render.

It fails closed. A kernel without Landlock renders nothing (`no_sandbox`); there is no flag to run
without the sandbox. Memory and process count are the container's cgroup's to bound.

**Measuring `read_only` for an image.** Run the end-to-end tests in the image. A path the engines
need and the list lacks shows as an engine failure naming it, or as a tool's own error. Measured
on Fedora 44 with TeX Live 2026:
- the list above;
- `/etc/paperspecs`, without which xdvipdfmx refuses `a4`.

**The escape tests** (`cargo test -p mae-render --test sandbox_escape`):
- They try every way out the sandbox closes:
  - reads, writes and execs outside the list, and a hard link from outside into the job;
  - every socket family, a connect to live pathname and abstract Unix sockets, and TCP;
  - x32, `int 0x80` and io_uring;
  - `setsid` and `setpgid`;
  - `ptrace` and `process_vm_readv`;
  - the CPU limit.
- Each denial is paired with a control that must be allowed.
- Run them in the image, under the runtime and kernel that will run it, and record both.

**Recorded runs:**

| date | kernel | runtime | result |
|---|---|---|---|
| 2026-12-14 | 7.2.6 (Fedora 44 based) | host, unconfined | 31/31 |
| 2026-12-14 | 7.2.6 (Fedora 44 based) | rootless podman 5.8.4, default seccomp | 31/31 |
| 2026-12-15 | 5.14.0-741.27.1.el9_9 (AlmaLinux 9.9) | rootless podman 5.8.2, default seccomp, SELinux enforcing (`container_t`) | 31/31 |

The EL9.9 run is of the deployment class, not a specific host: a throwaway VM from the stock
AlmaLinux 9.9 GenericCloud image, with the test binary in a `fedora:44` container.

**What the runs showed:**
- On the Fedora-based kernel, the x32 bypass the filter closes is open both on the host and under
  podman's default seccomp profile: outside the sandbox, an x32 `socket` succeeds in both places.
- The EL9.9 kernel has no x32 ABI, so there the case proves nothing. The filter's x32 refusal is
  defence for kernels that have it.
- `int 0x80` works outside the sandbox on both kernels, and the filter kills it on both.

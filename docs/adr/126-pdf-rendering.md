# ADR-126: Rendering a document to PDF: a separate, sandboxed `mae-render`, styled only by configuration

**Status:** Proposed (design), 2026-12-14.
**Relates to:** ADR-113 D6 (the client renders a revision's PDF and declares its `source_sha256`;
the daemon records it and never renders), ADR-112 (mae-org, whose HTML is the input), ADR-119 (the
web core), ADR-115 (the blob upload a rendered PDF takes), ADR-109 (the hosted resource budget), and
ADR-124 (an agent can author content: the renderer's input is not trusted). The browser client's
render, its requirements and its tests are the input.

## Context

**What exists.**
- `mae-export` renders Org and Markdown to HTML and Markdown. Nothing in MAE produces a PDF.
- The daemon stores PDFs (`kb/review.attach_rendered_pdf`, `attach_signed_pdf`) and records the
  source a client declares it rendered. The only program it spawns is `git`.
- The browser client renders in its own server: mae-org's HTML of a frozen revision, through pandoc
  to LaTeX with a template and a house style package, compiled twice by xelatex. All style comes
  from configuration, with each file pinned by SHA-256.

Every deployment that wants PDFs would rebuild that. The rules that decide whether a PDF is
acceptable belong with MAE, so that every client renders the same revision to the same bytes and
refuses the same defects. Those rules are the refusals, reproducibility and the confinement of the
engine.

**The danger.** TeX is a programming language with file I/O. With shell escape it runs commands,
and without it a document can still read files line by line. Document content comes from KB members
and, under ADR-118 and ADR-124, from agents. The renderer must treat it as hostile.

**Prior art: engine flags are not a boundary.**
- Checkoway, Shacham and Rescorla ("Are text-only data formats safe? Or, use this LaTeX class file
  to Pwn your computer", 2010) showed TeX reading and writing arbitrary files. They concluded that
  confining the whole process with the operating system's isolation is the promising approach.
- Lacombe et al. ("Can you accept LaTeX files from strangers? Ten years later", 2021) found that
  restricted commands still leave `\read`. They single out cloud services that compile submitted
  sources as the exposed case.
- LuaTeX CVE-2023-32700 let a document run shell commands **with shell escape disabled**.
- Tectonic's untrusted mode was bypassed through its command blocklist (`^^` escapes, `\csname`).
- pandoc's `--sandbox` confines its readers and writers only. It did not block CVE-2023-35936 (a file
  write during PDF output). pandoc's manual asks for a timeout on untrusted input.
- Overleaf runs every compile in its own container with no network. It calls its edition without
  that unfit wherever users must be isolated from each other.

## Decision

### D1. Rendering never runs in the daemon's process
- A separate binary, `mae-render`, renders one document per invocation.
- **Input:**
  - the HTML that mae-org renders from a frozen revision, on stdin;
  - the document's metadata as JSON on file descriptor 3: title, named fields, copy kind, language,
    epoch and profile. It is document content, so it never goes in argv, which other local users can
    read and which caps one argument at 128 KiB;
  - a read-only directory of the revision's attachments, each named by its SHA-256 and checked
    against its name before the render. mae-render rewrites each `<img>` source that names an
    attachment to its file, and refuses any other source: the job has no network (D4).
- **Output:**
  - **exit 0:** stdout carries the whole PDF, written only once it is complete. File descriptor 4
    carries a result JSON with the fingerprint (D5) and the engine versions.
  - **exit 2:** the document is refused, for its author to fix (D6). File descriptor 4 carries the
    reasons.
  - **exit 3:** the operator's side failed: a pin mismatch, no sandbox, a limit, an engine crash
    (D6). File descriptor 4 carries the failure.
  - All engine output goes to stderr, never stdout.
- TeX is never linked into `mae-daemon` and never runs in its process. Whether the daemon may spawn
  `mae-render` is decided by D7.

### D2. All style is configuration, every file pinned by hash
- An `[export]` configuration holds **named profiles**, and a request names one or takes the
  default. A profile names:
  - its engine (D9);
  - the template and the style package, each as a path and a SHA-256;
  - a fonts directory and the SHA-256 of its `SHA256SUMS` manifest. The manifest is in
    `sha256sum -c` form with flat names (no `/`, no `..`), and the directory must hold exactly the
    files it lists, so the engine cannot reach an unpinned font;
  - the font size and page geometry;
  - the furniture: header and footer texts per copy kind and a draft mark per language, as
    `{field}` patterns filled from the document's fields.
- A file whose hash does not match is not used: the render is refused, never done with what is on
  disk.
- The defaults are generic data files shipped with MAE and carry no organisation's identity. A
  deployment's own style is mounted from its own repository and never enters MAE's.

### D3. Document text never reaches TeX as code
- Everything from the document goes to pandoc as metadata (`-M`), which pandoc escapes: the title,
  the fields and the filled furniture.
- Only operator configuration goes as template variables (`-V`), each checked against a grammar
  first:
  - a size is `\d{1,2}pt`;
  - geometry is a list of `key` or `key=<number><unit>`;
  - a path is absolute and plain;
  - a package name is a bare `.sty` name.
- The body is HTML read by pandoc's HTML reader, so raw TeX in it is text, not code. A test holds
  that: a body containing `\input{…}` prints those characters.

### D4. Every job runs in an operating-system sandbox, and there is no unsandboxed mode
**The required property:**
- the job's fresh temporary directory is the only writable path;
- the input, the TeX tree, the profile's files and the fonts are read-only, and nothing else is
  readable;
- there is no network;
- CPU time, memory, process count and wall-clock time are limited.

`mae-render` checks that the sandbox is in force before it runs pandoc. Where it cannot establish
one it refuses: there is no flag to run without it. Development on a platform without the mechanism
renders in the container image (D8).

The engine flags stay on as defence in depth, never as the boundary: `-no-shell-escape`,
`shell_escape=f`, `openin_any=p`, `openout_any=p` and pandoc's `--sandbox`.

Every cache the engines write is inside the job directory or read-only in the image: `TEXMFVAR`,
`TEXMFCACHE`, `XDG_CACHE_HOME` and fontconfig's cache, which is prebuilt in the image. Otherwise
xelatex writes under `$HOME`, which breaks either the sandbox or reproducibility.

**Where it runs decides the mechanism.** `mae-render` is expected to run inside a client's own
container, unprivileged, under the runtime's default seccomp profile. There, creating user
namespaces is often refused, which rules out bubblewrap and any network namespace. So the mechanism
must need no privilege and no namespace. A kernel's version line does not say which Landlock ABI it
has: enterprise kernels backport it, and one measured with a 5.14 version line reports ABI 6. Only
the ABI the kernel reports counts. The leading candidate, applied by `mae-render` to itself
after `no_new_privs` and inherited by the engines:
- Landlock filesystem rules for the paths above;
- a seccomp filter refusing `socket()` for **every** family, `AF_UNIX` included, which closes the
  network without a namespace. Landlock's filesystem rights do not cover connecting to a Unix socket,
  and its scoping of abstract sockets needs ABI 6, so allowing `AF_UNIX` would let an
  escaped engine reach any socket visible in the container. Neither pandoc nor xelatex needs one.
  `socketpair()` is refused too, unless a measured need appears; an exception names that need;
- resource limits (`RLIMIT_CPU`, `RLIMIT_AS`, `RLIMIT_NPROC`, `RLIMIT_FSIZE`) and a wall-clock kill.

Where the kernel reports Landlock ABI 4 or later, its network rules are added, and from ABI 6 its
scoping of abstract Unix sockets and signals: as defence in depth only. The seccomp filter stays the
boundary.

R1 chooses and records the mechanism. **The escape tests run in the image, under the container
runtime and on the kernel class that will run it**, and the record names the kernel and runtime they
passed on. A pass on a developer machine proves nothing about the deployment.

**If the target kernel has no Landlock,** the filesystem rules cannot be applied and D4 refuses every
render there. Running without them is not a fallback: copied into a client's image, the engine could
read whatever that client's container holds, its credentials included. What remains is to give the
renderer a filesystem of its own: a separate long-running render container, holding only the image,
that the platform starts and the client reaches over a socket. That is the platform's decision, and
it is taken from the R1 feature check's result, not assumed beforehand.

**Tests:** a document that tries any of these must fail, and a job over a limit is killed:
- `\input` or `\openin` of a host file;
- `\write18`;
- `\openout` outside the job directory;
- a network fetch;
- a connect to a pathname Unix socket and to an abstract one.

### D5. The same input renders to the same bytes, and says what it was rendered from
- **Fixed inputs:**
  - `SOURCE_DATE_EPOCH` is the revision's frozen time, with `FORCE_SOURCE_DATE=1`;
  - `TZ=UTC` and `LC_ALL=C.UTF-8`;
  - the producer string is fixed.
- **The fingerprint** is a SHA-256 over:
  - the input HTML, the metadata and every attachment's hash;
  - the profile, with every pinned file's hash;
  - the engine versions as the tools report them (pandoc, xelatex, the TeX distribution).
- Anyone holding the same image and revision can re-render and compare bytes.
- ADR-113's `source_sha256` stays the client's declaration. The fingerprint does not replace it; it
  makes the declaration checkable.

### D6. A defect refuses the PDF; it never ships a degraded one
Every reason has a `kind` from a closed, stable set and structured fields, never prose, so a client
can say it in its own language.

**The document's defects (exit 2), for its author:**
- `overfull`: a line overflowing the margin by more than the profile's `max_overfull_pt` (default
  3 pt), with its source line and size;
- `placeholder`: an unfilled `[WORD: …]` placeholder in the printed text, outside a draft copy;
- `empty_link`: a link with no target;
- `image`: an image source that is not one of the revision's attachments;
- `html_too_large`, `attachments_too_large`, `pdf_too_large`: past the profile's limits.

**The operator's side (exit 3):** a pin mismatch, a configuration error, no sandbox, a resource or
time limit, an engine error, or `hyphenation`: the document's language is not hyphenated by its own
rules. The author can do nothing about these.

Hyphenation is checked by a **positive marker**, failing closed. A template prints which rules are
in force (`english` or `own`) on a line of its own, and no marker, or English rules for another
language, refuses. The absence of babel's warning proves nothing: loaded with `provide=*`, a language
without patterns falls back to English rules with no warning, which was measured.

### D7. The daemon route waits for a measurement
- The first consumer is a client's server invoking `mae-render` as a command. Until a later phase
  decides otherwise, the daemon keeps ADR-113 D6: it stores and records, and never renders.
- A `kb/export.pdf` route that spawns `mae-render` is phase R3. It comes only after render time and
  memory are measured on the hosted hardware class (ADR-109). It needs its own concurrency cap and
  the same sandbox.

### D8. The renderer ships as a container image with pinned tools
- `mae-render` needs pandoc and a TeX distribution, which are not Rust dependencies. It ships as a
  container image with exact versions, so the fingerprint names them.
- Fonts are static. The browser client found that a variable monospace font breaks xdvipdfmx.
- The image carries hyphenation patterns for every language a profile accepts. Without them, every
  render in that language is refused (D6).
- pandoc and TeX run as separate programs and are never linked, so their licences do not combine
  with MAE's.

### D9. TeX first; the engine is a profile field
- TeX (pandoc → LaTeX → xelatex) is the first engine because existing house styles are LaTeX
  packages.
- Typst was considered:
  - it is a Rust library with no shell primitive and root-confined file access (its own source notes
    that a symlink can still escape the root);
  - it honours `SOURCE_DATE_EPOCH`;
  - in-process, it would remove most of the attack surface above;
  - it would make every existing house style a rewrite.
- The engine is a per-profile field, so Typst can be added as a second engine without changing
  D1–D8.

## Consequences

- Every deployment renders the same revision to the same bytes, refuses the same defects, and
  styles its PDFs without patching MAE.
- MAE takes on a container image with a TeX distribution, and its upkeep. The image's size and the
  sandbox are real costs. They are accepted because the alternative is every client running TeX on
  hostile input in its own way.
- No platform without the sandbox mechanism renders outside the container image.

## Phases

- **R1. `[export]` and `mae-render`:**
  - profile configuration with hash pins and grammar checks;
  - the TeX engine with the D3 boundaries;
  - D6's refusals as pure functions with unit tests (ported from the browser client's tested
    logic, with its mutants);
  - the D1 command contract;
  - the D4 sandbox and its escape tests, run in the image under the deployment's runtime.
- **R2. Reproducibility:**
  - the D5 fingerprint;
  - a test that renders twice in the image and compares bytes;
  - a test that changing any pinned file changes the fingerprint.
- **R3. The daemon route.** After the D7 measurement.

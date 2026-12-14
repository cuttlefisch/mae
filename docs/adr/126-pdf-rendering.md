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
- **Input:** the HTML that mae-org renders from a frozen revision, plus the document's metadata as
  JSON: title, named fields, copy kind, language, epoch and profile.
- **Output:** either the PDF bytes and a render fingerprint (D5), or a refusal (D6). The refusal is a
  non-zero exit and a JSON list of reasons.
- TeX is never linked into `mae-daemon` and never runs in its process. Whether the daemon may spawn
  `mae-render` is decided by D7.

### D2. All style is configuration, every file pinned by hash
- An `[export]` configuration holds **named profiles**, and a request names one or takes the
  default. A profile names:
  - its engine (D9);
  - the template and the style package, each as a path and a SHA-256;
  - a fonts directory, with a `SHA256SUMS` manifest of its files;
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

The mechanism is chosen in phase R1 and recorded there. On Linux, the candidates are:
- Landlock rules and a new user and network namespace, which `mae-render` applies to itself and the
  engine inherits;
- bubblewrap.

**Tests:** a document that tries any of these must fail, and a job over a limit is killed:
- `\input` or `\openin` of a host file;
- `\write18`;
- `\openout` outside the job directory;
- a network fetch.

### D5. The same input renders to the same bytes, and says what it was rendered from
- **Fixed inputs:**
  - `SOURCE_DATE_EPOCH` is the revision's frozen time, with `FORCE_SOURCE_DATE=1`;
  - `TZ=UTC` and `LC_ALL=C.UTF-8`;
  - the producer string is fixed.
- **The fingerprint** is a SHA-256 over:
  - the input HTML and the metadata;
  - the profile, with every pinned file's hash;
  - the engine versions as the tools report them (pandoc, xelatex, the TeX distribution).
- Anyone holding the same image and revision can re-render and compare bytes.
- ADR-113's `source_sha256` stays the client's declaration. The fingerprint does not replace it; it
  makes the declaration checkable.

### D6. A defect refuses the PDF; it never ships a degraded one
These are refused, each reason with a kind and a detail:
- a line overflowing the margin by more than the profile's `max_overfull_pt` (default 3 pt);
- an unfilled placeholder in the printed text, outside a draft copy (the pattern comes from the
  profile);
- a link with no target;
- missing hyphenation patterns for the document's language;
- an engine error;
- a limit reached.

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
  - the D4 sandbox and its escape tests.
- **R2. Reproducibility:**
  - the D5 fingerprint;
  - a test that renders twice in the image and compares bytes;
  - a test that changing any pinned file changes the fingerprint.
- **R3. The daemon route.** After the D7 measurement.

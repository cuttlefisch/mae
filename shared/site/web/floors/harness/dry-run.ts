// SPDX-License-Identifier: GPL-3.0-or-later
// B13's dry-run page (ADR-122 Amendment 4): the protocol end to end on one
// machine, from a file:// page, before a real session runs in the host's app.
// `npm run dry-run` bundles it with the view and the stylesheet into one HTML
// file. The organiser enters the participant's code and place in the
// schedule; the participant answers each task by picking it in the view (a
// node, or a faceplate's cell); the session ends with a per-variant summary
// and the log as a JSON download. Nothing leaves the browser.

import {
  mount,
  parseModel,
  renderFaceplate,
  type FaceplateHandle,
  type StackHandle,
} from "../src/stack/index";
import {
  assign,
  createLog,
  scaleEstate,
  tasks,
  B13_SHAPE,
  PARTICIPANT,
  type Answer,
  type Assigned,
  type Log,
} from "../src/b13/index";

const WORDS = {
  en: {
    title: "Floors: B13 dry run",
    participant: "Participant code",
    order: "Place in the schedule (0, 1, 2, …)",
    seed: "Task seed",
    count: "Tasks",
    variants: "Clearances, in the schedule's order",
    start: "Start",
    badCode: "A code is letters, digits and hyphens, at most eight.",
    task: (i: number, n: number) => `Task ${i} of ${n}`,
    picked: "Your answer:",
    none: "nothing picked yet",
    answer: "Answer",
    skip: "Skip",
    done: "Done. Thank you.",
    variant: "Clearance",
    tasks: "Tasks",
    right: "Right",
    wrong: "Wrong",
    skipped: "Skipped",
    median: "Median time, right answers (s)",
    download: "Download the log (JSON)",
  },
  es: {
    title: "Pisos: ensayo de B13",
    participant: "Código del participante",
    order: "Lugar en el calendario (0, 1, 2, …)",
    seed: "Semilla de las tareas",
    count: "Tareas",
    variants: "Holguras, en el orden del calendario",
    start: "Empezar",
    badCode: "Un código son letras, dígitos y guiones, ocho como mucho.",
    task: (i: number, n: number) => `Tarea ${i} de ${n}`,
    picked: "Tu respuesta:",
    none: "nada elegido todavía",
    answer: "Responder",
    skip: "Saltar",
    done: "Terminado. Gracias.",
    variant: "Holgura",
    tasks: "Tareas",
    right: "Bien",
    wrong: "Mal",
    skipped: "Saltadas",
    median: "Tiempo mediano, respuestas bien (s)",
    download: "Descargar el registro (JSON)",
  },
};
type Lang = keyof typeof WORDS;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, text = "") => {
  const e = document.createElement(tag);
  e.textContent = text;
  return e;
};

function start(
  lang: Lang,
  code: string,
  order: number,
  seed: number,
  count: number,
  variants: number[],
): void {
  const w = WORDS[lang];
  const doc = scaleEstate();
  const model = parseModel(doc);
  const run: Assigned[] = assign(tasks(model, { seed, count }), order, variants);
  const log: Log = createLog({
    participant: code,
    shape: B13_SHAPE,
    taskSeed: seed,
    startedAt: new Date(),
  });
  const labels = new Map(model.nodes.map((n) => [n.id, n.label]));

  $("setup").hidden = true;
  $("session").hidden = false;
  const side = $("faceplate");
  let plate: FaceplateHandle | null = null;
  let picked: Answer | null = null;
  const show = () =>
    ($("picked").textContent = picked
      ? `${labels.get(picked.node) ?? picked.node}${picked.port ? ` · ${picked.port}` : ""}`
      : w.none);

  const view: StackHandle = mount($("stage"), doc, {
    locale: lang,
    faceplate: "host",
    onSelect: (id) => {
      picked = id ? { node: id } : null;
      show();
    },
    onFaceplate: (id) => {
      plate?.destroy();
      plate = null;
      side.replaceChildren();
      side.hidden = id === null;
      if (id === null) return;
      plate = renderFaceplate(side, model, id, {
        locale: lang,
        headingLevel: 3,
        onPick: (p) => {
          picked = p ? { node: p.node, port: p.port } : { node: id };
          view.highlight(p ? p.path.map((s) => ("panel" in s ? s.panel : s.node)) : null);
          show();
        },
      });
    },
  });

  let i = 0;
  let t0 = 0;
  const next = () => {
    const a = run[i];
    if (!a) return finish();
    view.setCollapseClearance(a.variant);
    view.select(null);
    view.faceplate(null);
    view.highlight(null);
    view.resetView();
    picked = null;
    show();
    $("progress").textContent = w.task(i + 1, run.length);
    $("question").textContent = a.task.question[lang];
    t0 = performance.now();
  };
  const settle = (answer: Answer | null) => {
    log.record(run[i]!, answer, performance.now() - t0);
    i++;
    next();
  };
  $("answer").onclick = () => picked && settle(picked);
  $("skip").onclick = () => settle(null);
  setInterval(() => {
    if (i < run.length) $("clock").textContent = `${Math.floor((performance.now() - t0) / 1000)} s`;
  }, 250);

  function finish(): void {
    view.destroy();
    $("session").hidden = true;
    $("end").hidden = false;
    const table = $("summary");
    const head = el("tr");
    for (const h of [w.variant, w.tasks, w.right, w.wrong, w.skipped, w.median])
      head.append(el("th", h));
    table.replaceChildren(head);
    for (const s of log.summary()) {
      const r = el("tr");
      for (const c of [
        s.variant,
        s.tasks,
        s.right,
        s.wrong,
        s.skipped,
        s.medianMs === null ? "–" : (s.medianMs / 1000).toFixed(1),
      ])
        r.append(el("td", String(c)));
      table.append(r);
    }
    const json = JSON.stringify(log.toJSON(), null, 2);
    $("log").textContent = json;
    $("download").onclick = () => {
      const a = el("a");
      a.href = URL.createObjectURL(new Blob([json], { type: "application/json" }));
      a.download = `b13-${code}-${log.toJSON().startedAt.replace(/[:.]/g, "-")}.json`;
      a.click();
      URL.revokeObjectURL(a.href);
    };
  }
  // for the browser suite, which answers through the view as a participant would
  (window as unknown as { dryRun: unknown }).dryRun = { view, current: () => run[i] };
  next();
}

function setup(): void {
  const lang: Lang = new URLSearchParams(location.search).get("lang") === "es" ? "es" : "en";
  const w = WORDS[lang];
  document.documentElement.lang = lang;
  document.title = w.title;
  $("heading").textContent = w.title;
  for (const [id, text] of [
    ["l-code", w.participant],
    ["l-order", w.order],
    ["l-seed", w.seed],
    ["l-count", w.count],
    ["l-variants", w.variants],
    ["start", w.start],
    ["answer", w.answer],
    ["skip", w.skip],
    ["l-picked", w.picked],
    ["done", w.done],
    ["download", w.download],
  ] as const)
    $(id).textContent = text;
  $<HTMLFormElement>("setup").onsubmit = (e) => {
    e.preventDefault();
    $("error").textContent = "";
    const code = $<HTMLInputElement>("code").value.trim();
    const num = (id: string) => Number($<HTMLInputElement>(id).value);
    if (!PARTICIPANT.test(code)) {
      $("error").textContent = w.badCode;
      return;
    }
    try {
      // one clearance fixes every task at it (practice, the held-out session)
      const variants = $<HTMLInputElement>("variants")
        .value.split(",")
        .map((x) => Number(x.trim()));
      start(lang, code, num("order"), num("seed"), num("count"), variants);
    } catch (err) {
      // a schedule place, seed or count the harness refuses: say so, start nothing
      $("error").textContent = err instanceof Error ? err.message : String(err);
    }
  };
}

setup();

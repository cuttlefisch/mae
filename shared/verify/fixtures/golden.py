"""Write mae-verify's golden kernel fixtures (maeverify-golden/1).

Each spec states, from ADR-123's semantics, the verdict the prover must reach
and whether each certificate must be accepted. Certificates marked "prover"
are taken from `mae-verify run`'s report, never typed; "from:NAME" borrows
the prover certificate of another spec (to try a valid-looking certificate on
a snapshot where it must not hold). The script stops if the prover's verdict
differs from the one stated.

The JSON files in golden/ are the fixtures; this script is how they were
written, kept so a new case is added the same way. Editing a fixture by hand
is allowed. Either way, the stated verdict and marks must come from the ADR's
semantics, never from what a kernel answers.

usage: python3 -I shared/verify/fixtures/golden.py target/debug/mae-verify shared/verify/fixtures/golden
"""
import json, os, subprocess, sys, tempfile

BIN, OUT = sys.argv[1], sys.argv[2]
AGE = 1000

SCHEMA = {"kinds": {
    "host": {"attrs": {"level": "int", "mfa": "bool", "zone": "sym"}},
    "flow": {"attrs": {"crosses": "bool", "port": "int"}, "from": "host", "to": "host"},
    "ev": {"attrs": {"src": "sym", "at": "int", "ok": "bool"}},
}}
ALL = [{"kind": k, "basis": ["r"], "as_of": 90} for k in ("host", "flow", "ev")]
R = {"id": "r", "kind": "ev"}
# The basis object for evidence fixtures: a host, so it is not itself evidence
# whose unknown attributes could make it count.
RH = {"id": "r", "kind": "host"}

def snap(objects, closed):
    return {"format": "maeverify/1", "instant": 100, "schema": SCHEMA,
            "closed": closed, "objects": objects}

def atom_each(*ids):
    return {"c": "each", "items": [{"id": i, "p": {"c": "atom"}} for i in ids]}

MFA = "(forall (h host) (= (attr h mfa) #t))"
NOPATH = ('(no-path (s host (= (attr s zone) "out")) (d host (= (attr d level) 2)) '
          '(flow) (unless (g host (= (attr g mfa) #t))))')
FRESH = ("(exists (e ev) (and (= (attr e ok) #t) (<= (attr e at) instant) "
         "(<= (- instant (attr e at)) 30)))")
TWO = "(at-least 2 (e ev) (= (attr e ok) #t) src)"

def host(i, **a):
    return {"id": i, "kind": "host", "attrs": a}

def flow(i, f, t):
    return {"id": i, "kind": "flow", "from": f, "to": t, "attrs": {}}

def path(m_mfa):
    m = host("m", zone="dmz", level=1) if m_mfa is ... else host("m", zone="dmz", level=1, mfa=m_mfa)
    return [host("s", zone="out", level=0, mfa=False), m,
            host("d", zone="in", level=2, mfa=False), flow("e1", "s", "m"), flow("e2", "m", "d"), R]

def closure(basis, as_of):
    return [{"kind": "host", "basis": basis, "as_of": as_of}]

A_OK = [host("a", mfa=True), R]

# (name, about, snapshot, formula, verdict, [(cert name, claim, cert, accepted)])
SPECS = [
    ("forall-closed-passes", "Every host has MFA and the host inventory is closed: a pass.",
     snap(A_OK, ALL), MFA, "pass",
     [("prover", True, "prover", True),
      ("prover-for-false", False, "prover", False),
      ("an-object-twice", True, atom_each("a", "a"), False)]),
    ("forall-open-unknown", "Every known host has MFA, but the inventory is not closed: a missed host could lack it, so unknown (ADR-123 adversarial test 1).",
     snap(A_OK, []), MFA, "unknown",
     [("the-closed-pass", True, "from:forall-closed-passes", False)]),
    ("forall-counterexample-open-fails", "A host without MFA fails the forall even over an open kind: completions only add objects.",
     snap([host("a", mfa=False)], []), MFA, "fail",
     [("prover", False, "prover", True), ("prover-for-true", True, "prover", False)]),
    ("attr-unknown-is-not-false", "An absent attribute is unknown, not false: neither a pass nor a fail.",
     snap([host("a"), R], ALL), MFA, "unknown",
     [("atom-as-pass", True, atom_each("a"), False),
      ("atom-as-fail", False, {"c": "witness", "id": "a", "p": {"c": "atom"}}, False)]),
    ("attr-null-fails", "An attribute set to null is known absent, which is not #t: a fail.",
     snap([host("a", mfa=None), R], ALL), MFA, "fail",
     [("prover", False, "prover", True)]),
    ("certificate-skips-an-object", "A certificate for a forall must name every object: skipping b, or naming a twice, is refused; b is the counterexample.",
     snap([host("a", mfa=True), host("b", mfa=False), R], ALL), MFA, "fail",
     [("skips-b", True, atom_each("a"), False),
      ("a-twice", True, atom_each("a", "a"), False),
      ("prover", False, "prover", True)]),
    ("closure-basis-resolves", "A closure claim with a basis that exists, dated before the instant and within the maximum age, closes the kind.",
     snap(A_OK, closure(["r"], 90)), MFA, "pass",
     [("each-a", True, atom_each("a"), True)]),
    ("closure-basis-empty", "A closure claim with no basis is refused, so the kind stays open (ADR-123 adversarial test 1).",
     snap(A_OK, closure([], 90)), MFA, "unknown",
     [("each-a", True, atom_each("a"), False)]),
    ("closure-basis-missing", "A closure claim whose basis does not resolve is refused.",
     snap(A_OK, closure(["missing"], 90)), MFA, "unknown",
     [("each-a", True, atom_each("a"), False)]),
    ("closure-dated-after-instant", "A closure claim dated after the instant is refused.",
     snap(A_OK, closure(["r"], 101)), MFA, "unknown",
     [("each-a", True, atom_each("a"), False)]),
    ("closure-age-at-maximum", "A closure claim exactly the maximum age old (1000 s) is accepted: the bound is inclusive.",
     snap(A_OK, closure(["r"], 100 - AGE)), MFA, "pass",
     [("each-a", True, atom_each("a"), True)]),
    ("closure-age-past-maximum", "A closure claim one second past the maximum age is refused.",
     snap(A_OK, closure(["r"], 100 - AGE - 1)), MFA, "unknown",
     [("each-a", True, atom_each("a"), False)]),
    ("no-path-blocked-destination", "s reaches d only into d itself, which demands a second factor: no unguarded path (ADR-123 adversarial test 2).",
     snap([host("s", zone="out", level=0, mfa=False), host("d", zone="in", level=2, mfa=True),
           flow("e", "s", "d"), R], ALL), NOPATH, "pass",
     [("prover", True, "prover", True), ("prover-for-false", False, "prover", False)]),
    ("no-path-unguarded-fails", "s -> m -> d with no host demanding a second factor: a fail.",
     snap(path(False), ALL), NOPATH, "fail",
     [("prover", False, "prover", True),
      ("invariant-not-closed", True, {"c": "no-path-true", "inv": ["s"],
       "src_out": [{"id": "m", "p": {"c": "atom"}}, {"id": "d", "p": {"c": "atom"}}],
       "blocked": [], "dst_out": [{"id": "m", "p": {"c": "atom"}}]}, False)]),
    ("no-path-guarded-passes", "The same path, with m demanding a second factor: a pass.",
     snap(path(True), ALL), NOPATH, "pass",
     [("prover", True, "prover", True)]),
    ("no-path-unknown-guard", "Whether m demands a second factor is unknown, so whether the path is blocked is unknown (ADR-123 adversarial test 2).",
     snap(path(...), ALL), NOPATH, "unknown",
     [("the-guarded-pass", True, "from:no-path-guarded-passes", False),
      ("the-unguarded-fail", False, "from:no-path-unguarded-fails", False)]),
    ("no-path-open-edges", "No edge is known, but flows are not closed: an unknown flow could join them, so no separation is proved.",
     snap([host("s", zone="out", level=0, mfa=False), host("d", zone="in", level=2, mfa=False), R],
          closure(["r"], 90)), NOPATH, "unknown",
     [("the-blocked-pass", True, "from:no-path-blocked-destination", False)]),
    ("evidence-from-the-future", "Evidence dated after the instant is not fresh (ADR-123 adversarial test 3).",
     snap([{"id": "x", "kind": "ev", "attrs": {"ok": True, "at": 150, "src": "probe"}}, RH], ALL),
     FRESH, "fail",
     [("prover", False, "prover", True),
      ("x-as-witness", True, {"c": "witness", "id": "x", "p": {"c": "atom"}}, False)]),
    ("evidence-fresh", "Evidence 10 s old, within 30 s: a pass.",
     snap([{"id": "x", "kind": "ev", "attrs": {"ok": True, "at": 90, "src": "probe"}}, RH], ALL),
     FRESH, "pass",
     [("prover", True, "prover", True)]),
    ("at-least-two-sources", "Two passing records from two sources: at least two distinct sources.",
     snap([{"id": "x", "kind": "ev", "attrs": {"ok": True, "src": "probe"}},
           {"id": "y", "kind": "ev", "attrs": {"ok": True, "src": "config"}}, RH], ALL),
     TWO, "pass",
     [("prover", True, "prover", True)]),
    ("at-least-one-source-twice", "Two records from one source are one source: a fail once evidence is closed.",
     snap([{"id": "x", "kind": "ev", "attrs": {"ok": True, "src": "probe"}},
           {"id": "y", "kind": "ev", "attrs": {"ok": True, "src": "probe"}}, RH], ALL),
     TWO, "fail",
     [("prover", False, "prover", True),
      ("both-as-two", True, {"c": "at-least-true", "items": [
          {"id": "x", "p": {"c": "atom"}}, {"id": "y", "p": {"c": "atom"}}]}, False)]),
]

def prove(s, formula):
    with tempfile.TemporaryDirectory() as d:
        sp, cp = os.path.join(d, "s.json"), os.path.join(d, "c.json")
        json.dump(s, open(sp, "w"))
        json.dump({"format": "maeverify-catalogue/1", "max_closure_age": AGE,
                   "requirements": [{"id": "x", "formula": formula}]}, open(cp, "w"))
        out = subprocess.run([BIN, "run", sp, cp], capture_output=True, text=True)
        if out.returncode == 3:
            sys.exit(f"mae-verify: {out.stderr}")
        r = json.loads(out.stdout)["results"][0]
        return r["verdict"], r.get("certificate")

provers = {}
for name, about, s, formula, verdict, certs in SPECS:
    got, cert = prove(s, formula)
    if got != verdict:
        sys.exit(f"{name}: stated {verdict}, the prover says {got}")
    provers[name] = cert

os.makedirs(OUT, exist_ok=True)
for n, (name, about, s, formula, verdict, certs) in enumerate(SPECS, 1):
    out = []
    for cname, claim, c, accepted in certs:
        if c == "prover":
            c = provers[name]
        elif isinstance(c, str) and c.startswith("from:"):
            c = provers[c[5:]]
        assert c is not None, (name, cname)
        out.append({"name": cname, "claim": claim, "cert": c, "accepted": accepted})
    doc = {"format": "maeverify-golden/1", "about": about, "snapshot": s,
           "max_closure_age": AGE, "formula": formula, "verdict": verdict, "certificates": out}
    with open(os.path.join(OUT, f"{n:02d}-{name}.json"), "w") as f:
        json.dump(doc, f, indent=1, ensure_ascii=False)
        f.write("\n")
print(f"{len(SPECS)} fixtures, {sum(len(c[5]) for c in SPECS)} certificates")

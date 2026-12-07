import Lean.Data.Json
import MaeVerify.Kernel

/-!
# Reading the Rust kernel's JSON

The executable twin reads a kernel-level case (`maeverify-kernel-case/1`, written by the
Rust differential test): a loaded snapshot with each edge's ends as object indices, its
closure claims, the policy, the formula and certificate in their serde JSON forms, and the
claim. It computes `closure_ok` from the claims, as `kernel.rs` does, and refuses a snapshot
that is not well formed (`wfB`, which implies `Snapshot.Wf`) or uses an id twice.
-/

namespace MaeVerify
open Lean (Json)

/-- A closure claim (`model::Closure`). -/
structure Closure where
  basis : List String
  asOf : Int

/-- `closure_ok`: a claim with a basis, every basis object in the snapshot, not dated after
the instant, and no older than the policy allows. -/
def closureOk (objects : List Obj) (instant maxAge : Int) (c : Option Closure) : Bool :=
  match c with
  | none => false
  | some c =>
    !c.basis.isEmpty && c.basis.all (fun b => objects.any (·.id == b)) &&
      decide (c.asOf ≤ instant) && inI64 (instant - c.asOf) && decide (instant - c.asOf ≤ maxAge)

/-- Every edge's ends are objects of the snapshot. -/
def wfB (S : Snapshot) : Bool :=
  S.objects.all fun o =>
    match o.ends with
    | some (a, b) => decide (a < S.objects.length) && decide (b < S.objects.length)
    | none => true

theorem wfB_wf {S : Snapshot} (h : wfB S = true) : S.Wf := by
  intro e a b he
  unfold Snapshot.endsAt at he
  cases ho : S.objects[e]? with
  | none => simp [ho] at he
  | some o =>
    simp only [ho, Option.bind_some] at he
    have := List.all_eq_true.mp h o (List.mem_of_getElem? ho)
    simp only [he, Bool.and_eq_true, decide_eq_true_eq] at this
    exact this

def uniqueIds (S : Snapshot) : Bool := decide (S.objects.map (·.id)).Nodup

private def field (j : Json) (k : String) : Except String Json := j.getObjVal? k
private def str (j : Json) (k : String) : Except String String := do (← field j k).getStr?
private def nat (j : Json) (k : String) : Except String Nat := do (← field j k).getNat?
private def arr (j : Json) (k : String) : Except String (List Json) := do
  return (← (← field j k).getArr?).toList

def decodeVal (j : Json) : Except String Val :=
  match j.getObjVal? "int", j.getObjVal? "bool", j.getObjVal? "sym" with
  | .ok v, _, _ => do return .int (← v.getInt?)
  | _, .ok v, _ => do return .bool (← v.getBool?)
  | _, _, .ok v => do return .sym (← v.getStr?)
  | _, _, _ => throw s!"not a value: {j.compress}"

def decodeObjRef (j : Json) : Except String ObjRef := do
  let v ← str j "v"
  match ← str j "o" with
  | "var" => return .var v
  | "from" => return .src v
  | "to" => return .dst v
  | o => throw s!"unknown object reference {o}"

partial def decodeTerm (j : Json) : Except String Term := do
  match ← str j "t" with
  | "int" => return .int (← (← field j "v").getInt?)
  | "bool" => return .bool (← (← field j "v").getBool?)
  | "sym" => return .sym (← str j "v")
  | "instant" => return .instant
  | "attr" => return .attr (← decodeObjRef (← field j "of")) (← str j "key")
  | "add" => return .add (← decodeTerm (← field j "a")) (← decodeTerm (← field j "b"))
  | "sub" => return .sub (← decodeTerm (← field j "a")) (← decodeTerm (← field j "b"))
  | t => throw s!"unknown term {t}"

mutual
  partial def decodeFormula (j : Json) : Except String Formula := do
    let sub := fun k => do decodeFormula (← field j k)
    match ← str j "f" with
    | "const" => return .const (← (← field j "v").getBool?)
    | "eq" => return .eq (← decodeTerm (← field j "a")) (← decodeTerm (← field j "b"))
    | "lt" => return .lt (← decodeTerm (← field j "a")) (← decodeTerm (← field j "b"))
    | "le" => return .le (← decodeTerm (← field j "a")) (← decodeTerm (← field j "b"))
    | "has" => return .has (← decodeObjRef (← field j "of")) (← str j "key")
    | "same" => return .same (← decodeObjRef (← field j "a")) (← decodeObjRef (← field j "b"))
    | "not" => return .not (← sub "p")
    | "and" => return .and (← (← arr j "ps").mapM decodeFormula)
    | "or" => return .or (← (← arr j "ps").mapM decodeFormula)
    | "implies" => return .implies (← sub "a") (← sub "b")
    | "forall" => return .all (← str j "var") (← str j "kind") (← sub "body")
    | "exists" => return .ex (← str j "var") (← str j "kind") (← sub "body")
    | "at-least" =>
      return .atLeast (← nat j "n") (← str j "var") (← str j "kind") (← sub "body") (← str j "key")
    | "no-path" =>
      return .noPath (← decodeSel (← field j "src")) (← decodeSel (← field j "dst"))
        (← (← arr j "rels").mapM (·.getStr?)) (← (← arr j "unless").mapM decodeSel)
    | f => throw s!"unknown formula {f}"

  partial def decodeSel (j : Json) : Except String Sel := do
    return .mk (← str j "var") (← str j "kind") (← decodeFormula (← field j "body"))
end

mutual
  partial def decodeCert (j : Json) : Except String Cert := do
    let sub := fun k => do decodeCert (← field j k)
    let items := fun k => do (← arr j k).mapM decodeItem
    match ← str j "c" with
    | "atom" => return .atom
    | "not" => return .not (← sub "p")
    | "all" => return .all (← (← arr j "ps").mapM decodeCert)
    | "pick" => return .pick (← nat j "i") (← sub "p")
    | "imp-left" => return .impLeft (← sub "p")
    | "imp-right" => return .impRight (← sub "p")
    | "imp-both" => return .impBoth (← sub "a") (← sub "b")
    | "each" => return .each (← items "items")
    | "witness" => return .witness (← str j "id") (← sub "p")
    | "at-least-true" => return .atLeastTrue (← items "items")
    | "at-least-false" => return .atLeastFalse (← items "excluded")
    | "no-path-true" =>
      return .noPathTrue (← (← arr j "inv").mapM (·.getStr?)) (← items "src_out")
        (← (← arr j "blocked").mapM decodeBlocked) (← items "dst_out")
    | "no-path-false" =>
      return .noPathFalse (← (← arr j "edges").mapM (·.getStr?)) (← sub "src") (← sub "dst")
        (← (← arr j "clear").mapM fun l => do (← l.getArr?).toList.mapM decodeCert)
    | c => throw s!"unknown certificate {c}"

  partial def decodeItem (j : Json) : Except String Item := do
    return .mk (← str j "id") (← decodeCert (← field j "p"))

  partial def decodeBlocked (j : Json) : Except String Blocked := do
    return .mk (← str j "id") (← nat j "sel") (← decodeCert (← field j "p"))
end

def decodeObj (j : Json) : Except String Obj := do
  let attrs ← (← arr j "attrs").mapM fun kv => do
    match ← kv.getArr? with
    | #[k, v] =>
      let k ← k.getStr?
      if v.isNull then return (k, none) else return (k, some (← decodeVal v))
    | _ => throw "an attribute is [key, value]"
  let ends ← match j.getObjValD "ends" with
    | .null => pure none
    | e => do
      match ← e.getArr? with
      | #[a, b] => pure (some ((← a.getNat?), (← b.getNat?)))
      | _ => throw "ends are [from, to]"
  return { id := ← str j "id", kind := ← str j "kind", attrs, ends }

/-- One case: the snapshot, the formula, the claim and the certificate. -/
structure Case where
  snap : Snapshot
  formula : Formula
  claim : Bool
  cert : Cert

def decodeCase (j : Json) : Except String Case := do
  let instant ← (← field j "instant").getInt?
  let maxAge ← (← field j "max_closure_age").getInt?
  let objects ← (← arr j "objects").mapM decodeObj
  let closed ← (← arr j "closed").mapM fun c => do
    return (← str c "kind",
      ({ basis := ← (← arr c "basis").mapM (·.getStr?), asOf := ← (← field c "as_of").getInt? }
        : Closure))
  let closedOk := fun k => closureOk objects instant maxAge (closed.lookup k)
  return {
    snap := { instant, objects, closedOk }
    formula := ← decodeFormula (← field j "formula")
    claim := ← (← field j "claim").getBool?
    cert := ← decodeCert (← field j "cert") }

/-- The twin's verdict on one line: `accept`, `reject`, or `error: …` for input it cannot
read or a snapshot the Rust loader would not have produced. -/
def runLine (line : String) : String :=
  match Json.parse line >>= decodeCase with
  | .error e => s!"error: {e}"
  | .ok c =>
    if !wfB c.snap then "error: an edge end is not an object"
    else if !uniqueIds c.snap then "error: an id is used twice"
    else if check c.snap [] c.formula c.claim c.cert then "accept" else "reject"

end MaeVerify

import MaeVerify.Kernel

/-!
# Semantics (ADR-123 D2)

A complete model decides every attribute and fixes every kind's set of objects. A formula
is evaluated on it with plain two-valued logic, written independently of the kernel, as
`shared/verify/src/oracle.rs` is. Arithmetic here is exact: the kernel's 64-bit bound only
ever makes it say less.

A *completion* of a snapshot keeps every object it has (same id, kind and ends, every known
and absent attribute as it is), fills each unknown attribute with any value or with absent,
and may add objects of any kind whose closure claim the kernel does not accept. Filling an
unknown with a value of any type, not only the attribute's declared one, gives more
completions than the Rust oracle draws, so soundness here implies soundness there.
-/

namespace MaeVerify

structure MObj where
  id : String
  kind : String
  attrs : String → Option Val
  ends : Option (Nat × Nat)

structure Model where
  instant : Int
  objects : List MObj

def Model.resolve (M : Model) (env : Env) : ObjRef → Option Nat
  | .var v => env.lookup v
  | .src v => (env.lookup v).bind fun i => (M.objects[i]?.bind (·.ends)).map (·.1)
  | .dst v => (env.lookup v).bind fun i => (M.objects[i]?.bind (·.ends)).map (·.2)

/-- Exact arithmetic on two integers; anything else is absent, as in the oracle. -/
def mArith (f : Int → Int → Int) : Option Val → Option Val → Option Val
  | some (.int x), some (.int y) => some (.int (f x y))
  | _, _ => none

/-- A term's value: `none` is absent (and an ill-typed sum, as in the oracle). -/
def Model.term (M : Model) (env : Env) : Term → Option Val
  | .int n => some (.int n)
  | .bool b => some (.bool b)
  | .sym s => some (.sym s)
  | .instant => some (.int M.instant)
  | .attr o k => (M.resolve env o).bind fun i => M.objects[i]?.bind fun ob => ob.attrs k
  | .add a b => mArith (· + ·) (M.term env a) (M.term env b)
  | .sub a b => mArith (· - ·) (M.term env a) (M.term env b)

def Model.ofKind (M : Model) (k : String) : List Nat :=
  (List.range M.objects.length).filter fun i => M.objects[i]?.map (·.kind) == some k

def Model.kindIs (M : Model) (i : Nat) (k : String) : Bool := M.objects[i]?.map (·.kind) == some k

/-- One more edge: some `rels` edge goes from a source or an object of `prev` to `b`, and
`b` is not blocked. -/
def enters (M : Model) (rels : List String) (isSrc blocked : Nat → Bool) (prev : List Nat)
    (b : Nat) : Bool :=
  M.objects.any fun e =>
    rels.contains e.kind &&
      match e.ends with
      | some (a, b') => b' == b && (isSrc a || prev.contains a) && !blocked b
      | none => false

/-- The objects entered by a path of `rels` edges from a source, never entering a blocked
object: `n` rounds of one more edge, enough when `n` is the number of objects. -/
def entered (M : Model) (rels : List String) (isSrc blocked : Nat → Bool) : Nat → List Nat
  | 0 => []
  | n + 1 =>
    let prev := entered M rels isSrc blocked n
    (List.range M.objects.length).filter fun b =>
      prev.contains b || enters M rels isSrc blocked prev b

mutual
  def Model.eval (M : Model) (env : Env) : Formula → Bool
    | .const b => b
    | .eq a b => M.term env a == M.term env b
    | .lt a b =>
      match M.term env a, M.term env b with
      | some (.int x), some (.int y) => decide (x < y)
      | _, _ => false
    | .le a b =>
      match M.term env a, M.term env b with
      | some (.int x), some (.int y) => decide (x ≤ y)
      | _, _ => false
    | .has o k =>
      match M.resolve env o with
      | some i => (M.objects[i]?.bind fun ob => ob.attrs k).isSome
      | none => false
    | .same a b => M.resolve env a == M.resolve env b
    | .not p => !M.eval env p
    | .and ps => M.evalAll env ps
    | .or ps => M.evalAny env ps
    | .implies a b => !M.eval env a || M.eval env b
    | .all v k body => M.evalForall env v body (M.ofKind k)
    | .ex v k body => M.evalExists env v body (M.ofKind k)
    | .atLeast n v k body key =>
      decide (n ≤ (M.keysWhere env v body key (M.ofKind k)).eraseDups.length)
    | .noPath src dst rels us =>
      let isSrc := fun a => M.evalSel env src a
      let blocked := fun b => M.evalSels env us b
      !(entered M rels isSrc blocked M.objects.length).any fun b => M.evalSel env dst b
  termination_by φ => (sizeOf φ, 0)

  def Model.evalAll (M : Model) (env : Env) : List Formula → Bool
    | [] => true
    | p :: ps => M.eval env p && M.evalAll env ps
  termination_by ps => (sizeOf ps, 0)

  def Model.evalAny (M : Model) (env : Env) : List Formula → Bool
    | [] => false
    | p :: ps => M.eval env p || M.evalAny env ps
  termination_by ps => (sizeOf ps, 0)

  def Model.evalForall (M : Model) (env : Env) (v : String) : Formula → List Nat → Bool
    | _, [] => true
    | body, i :: is => M.eval ((v, i) :: env) body && M.evalForall env v body is
  termination_by body is => (sizeOf body, is.length + 1)

  def Model.evalExists (M : Model) (env : Env) (v : String) : Formula → List Nat → Bool
    | _, [] => false
    | body, i :: is => M.eval ((v, i) :: env) body || M.evalExists env v body is
  termination_by body is => (sizeOf body, is.length + 1)

  /-- The present `key` values of the objects in `is` for which `body` holds. -/
  def Model.keysWhere (M : Model) (env : Env) (v : String) : Formula → String → List Nat →
      List Val
    | _, _, [] => []
    | body, key, i :: is =>
      let rest := M.keysWhere env v body key is
      if M.eval ((v, i) :: env) body then
        match M.objects[i]?.bind fun ob => ob.attrs key with
        | some x => x :: rest
        | none => rest
      else rest
  termination_by body _ is => (sizeOf body, is.length + 1)

  /-- A selector holds of object `i`: `i` is of its kind and its body holds. -/
  def Model.evalSel (M : Model) (env : Env) : Sel → Nat → Bool
    | .mk v k body, i => M.kindIs i k && M.eval ((v, i) :: env) body
  termination_by s _ => (sizeOf s, 0)

  /-- Some `unless` selector holds of object `i`. -/
  def Model.evalSels (M : Model) (env : Env) : List Sel → Nat → Bool
    | [], _ => false
    | s :: ss, i => M.evalSel env s i || M.evalSels env ss i
  termination_by ss _ => (sizeOf ss, 0)
end

/-- What a completion keeps of one snapshot object. -/
structure Keeps (o : Obj) (m : MObj) : Prop where
  id : m.id = o.id
  kind : m.kind = o.kind
  ends : m.ends = o.ends
  absent : ∀ k, o.cell k = .absent → m.attrs k = none
  known : ∀ k x, o.cell k = .known x → m.attrs k = some x

/-- `M` is a completion of `S`. -/
structure Completes (S : Snapshot) (M : Model) : Prop where
  instant : M.instant = S.instant
  keeps : ∀ (i : Nat) (o : Obj), S.objects[i]? = some o → ∃ m, M.objects[i]? = some m ∧ Keeps o m
  extra : ∀ (i : Nat) (m : MObj), S.objects.length ≤ i → M.objects[i]? = some m → S.closedOk m.kind = false

end MaeVerify

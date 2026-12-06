import MaeVerify.Syntax

/-!
# The kernel (ADR-123 D1, D4)

The Lean twin of `shared/verify/src/kernel.rs`: it checks a certificate for a claimed value
of a formula on a snapshot, never searching. `Soundness.lean` proves that an accepted check
holds in every completion of the snapshot.

It covers every rule of the Rust kernel: atoms, the connectives, the two quantifiers,
`atLeast` and `noPath`. Its soundness assumes what the Rust loader guarantees of a snapshot
(`Snapshot.Wf`): every edge's ends are objects of the snapshot.
-/

namespace MaeVerify

/-- What a snapshot says about one attribute of one object. -/
inductive Cell where
  | unknown
  | absent
  | known (v : Val)
  deriving DecidableEq, Repr

/-- A snapshot object. An attribute not listed is unknown; listed as `none`, it is known
absent. -/
structure Obj where
  id : String
  kind : String
  attrs : List (String × Option Val)
  ends : Option (Nat × Nat)

def Obj.cell (o : Obj) (k : String) : Cell :=
  match o.attrs.lookup k with
  | none => .unknown
  | some none => .absent
  | some (some v) => .known v

/-- A snapshot. `closedOk k` says the closure claim on kind `k` is accepted under the
request's policy (`closure_ok` in the Rust kernel; `Snapshot.lean` computes it). -/
structure Snapshot where
  instant : Int
  objects : List Obj
  closedOk : String → Bool

/-- A variable binding: the most recent first. -/
abbrev Env := List (String × Nat)

def Snapshot.resolve (S : Snapshot) (env : Env) : ObjRef → Option Nat
  | .var v => env.lookup v
  | .src v => (env.lookup v).bind fun i => (S.objects[i]?.bind (·.ends)).map (·.1)
  | .dst v => (env.lookup v).bind fun i => (S.objects[i]?.bind (·.ends)).map (·.2)

/-- A term's value as the snapshot knows it. -/
inductive Tv where
  | unknown
  | absent
  | v (x : Val)
  deriving DecidableEq, Repr

/-- Whether an integer fits the 64 bits the Rust kernel computes in. -/
def inI64 (n : Int) : Bool := -9223372036854775808 ≤ n && n ≤ 9223372036854775807

/-- Checked arithmetic: unknown dominates, an overflow is unknown, an absent operand
makes the result absent, and an ill-typed operand decides nothing. -/
def arith (f : Int → Int → Int) : Tv → Tv → Tv
  | .unknown, _ => .unknown
  | _, .unknown => .unknown
  | .v (.int a), .v (.int b) => if inI64 (f a b) then .v (.int (f a b)) else .unknown
  | .absent, _ => .absent
  | _, .absent => .absent
  | _, _ => .unknown

def Snapshot.term (S : Snapshot) (env : Env) : Term → Tv
  | .int n => .v (.int n)
  | .bool b => .v (.bool b)
  | .sym s => .v (.sym s)
  | .instant => .v (.int S.instant)
  | .attr o k =>
    match S.resolve env o with
    | none => .unknown
    | some i =>
      match S.objects[i]? with
      | none => .unknown
      | some ob =>
        match ob.cell k with
        | .unknown => .unknown
        | .absent => .absent
        | .known x => .v x
  | .add a b => arith (· + ·) (S.term env a) (S.term env b)
  | .sub a b => arith (· - ·) (S.term env a) (S.term env b)

/-- An ordering of two term values: `none` when the snapshot cannot decide it. -/
def order (f : Int → Int → Bool) : Tv → Tv → Option Bool
  | .unknown, _ => none
  | _, .unknown => none
  | .v (.int x), .v (.int y) => some (f x y)
  | .absent, _ => some false
  | _, .absent => some false
  | _, _ => none

/-- An atom's three-valued value (`atom_value`). -/
def Snapshot.atom (S : Snapshot) (env : Env) : Formula → Option Bool
  | .const b => some b
  | .eq a b =>
    match S.term env a, S.term env b with
    | .unknown, _ => none
    | _, .unknown => none
    | x, y => some (decide (x = y))
  | .lt a b => order (fun x y => decide (x < y)) (S.term env a) (S.term env b)
  | .le a b => order (fun x y => decide (x ≤ y)) (S.term env a) (S.term env b)
  | .has o k =>
    match S.resolve env o with
    | none => none
    | some i =>
      match S.objects[i]? with
      | none => none
      | some ob =>
        match ob.cell k with
        | .unknown => none
        | .absent => some false
        | .known _ => some true
  | .same a b =>
    match S.resolve env a, S.resolve env b with
    | some i, some j => some (decide (i = j))
    | _, _ => none
  | _ => none

/-- Whether a formula is an atom: the kernel evaluates it, with no sub-certificate. -/
def Formula.isAtom : Formula → Bool
  | .const _ | .eq _ _ | .lt _ _ | .le _ _ | .has _ _ | .same _ _ => true
  | _ => false

/-- The objects of `k`, in the snapshot's order. -/
def Snapshot.ofKind (S : Snapshot) (k : String) : List Nat :=
  (List.range S.objects.length).filter fun i => S.objects[i]?.map (·.kind) == some k

/-- The object with id `id` and kind `k`. -/
def Snapshot.objectOf (S : Snapshot) (id k : String) : Option Nat :=
  (List.range S.objects.length).find? fun i =>
    S.objects[i]?.map (fun o => (o.id, o.kind)) == some (id, k)

/-- What the snapshot says about `key` on the object at `i`. -/
def Snapshot.cellAt (S : Snapshot) (i : Nat) (key : String) : Option Cell :=
  S.objects[i]?.map (·.cell key)

def Item.ident : Item → String
  | .mk id _ => id

/-- The objects an `atLeastFalse` certificate excludes. -/
def Snapshot.excludedIdx (S : Snapshot) (k : String) (items : List Item) : List Nat :=
  items.filterMap fun it => S.objectOf it.ident k

/-- How many distinct `key` values the objects of `k` outside `out` can still have: the
distinct known values, plus one for every unknown cell (`at_least_false`). -/
def Snapshot.remaining (S : Snapshot) (k key : String) (out : List Nat) : Nat :=
  let rest := (S.ofKind k).filter fun i => !out.contains i
  (rest.filterMap fun i => match S.cellAt i key with
    | some (.known x) => some x
    | _ => none).eraseDups.length +
  rest.countP fun i => S.cellAt i key == some .unknown

/-! ### `noPath` (ADR-123 D4) -/

def Sel.var : Sel → String | .mk v _ _ => v
def Sel.kind : Sel → String | .mk _ k _ => k
def Sel.body : Sel → Formula | .mk _ _ b => b
def Blocked.ident : Blocked → String | .mk id _ _ => id

/-- An object's index by id (`Snapshot::lookup`). -/
def Snapshot.lookup (S : Snapshot) (id : String) : Option Nat :=
  (List.range S.objects.length).find? fun i => S.objects[i]?.map (·.id) == some id

def Snapshot.idAt (S : Snapshot) (i : Nat) : Option String := S.objects[i]?.map (·.id)
def Snapshot.kindIs (S : Snapshot) (i : Nat) (k : String) : Bool :=
  S.objects[i]?.map (·.kind) == some k
def Snapshot.endsAt (S : Snapshot) (e : Nat) : Option (Nat × Nat) := S.objects[e]?.bind (·.ends)

/-- What the Rust loader guarantees: every edge's ends are objects of the snapshot. -/
def Snapshot.Wf (S : Snapshot) : Prop :=
  ∀ (e a b : Nat), S.endsAt e = some (a, b) → a < S.objects.length ∧ b < S.objects.length

/-- The edges of the relation kinds. -/
def Snapshot.relEdges (S : Snapshot) (rels : List String) : List Nat := rels.flatMap S.ofKind

/-- The invariant set's members. -/
def Snapshot.members (S : Snapshot) (inv : List String) : List Nat := inv.filterMap S.lookup

/-- The objects entered by an edge leaving a member. -/
def Snapshot.reached (S : Snapshot) (rels inv : List String) : List Nat :=
  (S.relEdges rels).filterMap fun e =>
    match S.endsAt e with
    | some (a, b) => if (S.members inv).contains a then some b else none
    | none => none

/-- The sources outside the invariant. -/
def Snapshot.outside (S : Snapshot) (src : Sel) (inv : List String) : List Nat :=
  (S.ofKind src.kind).filter fun i => !(S.members inv).contains i

def Snapshot.isBlockedId (S : Snapshot) (blocked : List Blocked) (b : Nat) : Bool :=
  match S.idAt b with
  | some id => (blocked.map Blocked.ident).contains id
  | none => false

/-- The reached members that may be destinations: not blocked, and of its kind. -/
def Snapshot.dstReached (S : Snapshot) (dst : Sel) (rels inv : List String)
    (blocked : List Blocked) : List Nat :=
  (S.reached rels inv).filter fun b => !S.isBlockedId blocked b && S.kindIs b dst.kind

def Snapshot.covered (S : Snapshot) (items : List Item) (i : Nat) : Bool :=
  match S.idAt i with
  | some id => (items.map Item.ident).contains id
  | none => false

/-- `no_path`'s checks that read no sub-certificate: the invariant resolves, every edge has
ends, no id is given twice, every outside source is excluded, and every edge leaving the
invariant enters a blocked object or a member, a covered one if it is of `dst`'s kind. -/
def Snapshot.noPathShape (S : Snapshot) (src dst : Sel) (rels inv : List String)
    (srcOut : List Item) (blocked : List Blocked) (dstOut : List Item) : Bool :=
  inv.all (fun id => (S.lookup id).isSome) &&
  (S.relEdges rels).all (fun e => (S.endsAt e).isSome) &&
  decide (srcOut.map Item.ident).Nodup && decide (blocked.map Blocked.ident).Nodup &&
  decide (dstOut.map Item.ident).Nodup &&
  (S.outside src inv).all (S.covered srcOut) &&
  (S.reached rels inv).all fun b =>
    S.isBlockedId blocked b ||
      ((S.members inv).contains b && (!S.kindIs b dst.kind || S.covered dstOut b))

/-- The objects after the first along a path of edge ids, starting at `p` (`path`). -/
def Snapshot.pathFrom (S : Snapshot) (rels : List String) : Nat → List String → Option (List Nat)
  | _, [] => some []
  | p, id :: ids =>
    match S.lookup id with
    | none => none
    | some e =>
      if (rels.any fun r => S.kindIs e r) then
        match S.endsAt e with
        | some (a, b) => if a == p then (S.pathFrom rels b ids).map (b :: ·) else none
        | none => none
      else none

/-- A path's first object and the objects after it, at least one. -/
def Snapshot.pathNodes (S : Snapshot) (rels : List String) : List String → Option (Nat × List Nat)
  | [] => none
  | id :: ids =>
    match S.lookup id with
    | none => none
    | some e =>
      if (rels.any fun r => S.kindIs e r) then
        match S.endsAt e with
        | some (a, b) => (S.pathFrom rels b ids).map fun rest => (a, b :: rest)
        | none => none
      else none

mutual
  /-- `check S env φ b c`: the certificate `c` proves that `φ` has value `b`. -/
  def check (S : Snapshot) (env : Env) : Formula → Bool → Cert → Bool
    | φ, b, .atom => φ.isAtom && S.atom env φ == some b
    | .not p, b, .not c => check S env p (!b) c
    | .and ps, true, .all cs => checkAll S env ps true cs
    | .or ps, false, .all cs => checkAll S env ps false cs
    | .and ps, false, .pick i c =>
      match ps[i]? with
      | some p => check S env p false c
      | none => false
    | .or ps, true, .pick i c =>
      match ps[i]? with
      | some p => check S env p true c
      | none => false
    | .implies a _, true, .impLeft c => check S env a false c
    | .implies _ b, true, .impRight c => check S env b true c
    | .implies a b, false, .impBoth ca cb => check S env a true ca && check S env b false cb
    | .all v k body, true, .each items =>
      S.closedOk k && checkEach S env v body true (S.ofKind k) items
    | .ex v k body, false, .each items =>
      S.closedOk k && checkEach S env v body false (S.ofKind k) items
    | .all v k body, false, .witness id c =>
      match S.objectOf id k with
      | some i => check S ((v, i) :: env) body false c
      | none => false
    | .ex v k body, true, .witness id c =>
      match S.objectOf id k with
      | some i => check S ((v, i) :: env) body true c
      | none => false
    | .atLeast n v k body key, true, .atLeastTrue items =>
      items.length == n && checkWitnesses S env v k body key [] items
    | .atLeast n v k body key, false, .atLeastFalse excluded =>
      S.closedOk k && checkExcluded S env v k body excluded &&
        decide (S.remaining k key (S.excludedIdx k excluded) < n)
    | .noPath src dst rels us, true, .noPathTrue inv srcOut blocked dstOut =>
      rels.all S.closedOk && S.noPathShape src dst rels inv srcOut blocked dstOut &&
        checkOut S env src false (S.outside src inv) srcOut &&
        checkBlocked S env us (S.reached rels inv) blocked &&
        checkOut S env dst false (S.dstReached dst rels inv blocked) dstOut
    | .noPath src dst rels us, false, .noPathFalse edges cs cd clear =>
      match S.pathNodes rels edges with
      | some (x0, xs) =>
        match xs.getLast? with
        | some xn =>
          S.kindIs x0 src.kind && S.kindIs xn dst.kind && checkClears S env us xs clear &&
            check S ((src.var, x0) :: env) src.body true cs &&
            check S ((dst.var, xn) :: env) dst.body true cd
        | none => false
      | none => false
    | _, _, _ => false

  /-- Each item's certificate gives `s`'s body value `b` at every target with its id. -/
  def checkOut (S : Snapshot) (env : Env) (s : Sel) (b : Bool) (targets : List Nat) :
      List Item → Bool
    | [] => true
    | .mk id c :: items =>
      targets.all (fun i => S.idAt i != some id || check S ((s.var, i) :: env) s.body b c) &&
        checkOut S env s b targets items

  /-- `blocks`: each entry's object satisfies the `unless` selector it names. -/
  def checkBlocked (S : Snapshot) (env : Env) (us : List Sel) (targets : List Nat) :
      List Blocked → Bool
    | [] => true
    | .mk id s c :: bs =>
      targets.all (fun b => S.idAt b != some id ||
        match us[s]? with
        | some sel => S.kindIs b sel.kind && check S ((sel.var, b) :: env) sel.body true c
        | none => false) &&
        checkBlocked S env us targets bs

  /-- Every object after a path's first fails every `unless` selector of its kind. -/
  def checkClears (S : Snapshot) (env : Env) (us : List Sel) :
      List Nat → List (List Cert) → Bool
    | [], [] => true
    | b :: bs, cl :: cls =>
      checkSels S env (us.filter fun s => S.kindIs b s.kind) b cl &&
        checkClears S env us bs cls
    | _, _ => false

  def checkSels (S : Snapshot) (env : Env) : List Sel → Nat → List Cert → Bool
    | [], _, [] => true
    | s :: ss, b, c :: cs =>
      check S ((s.var, b) :: env) s.body false c && checkSels S env ss b cs
    | _, _, _ => false

  /-- `at_least_true`: each item an object of the kind, its key known and unlike every
  earlier item's, and the body true of it. -/
  def checkWitnesses (S : Snapshot) (env : Env) (v k : String) (body : Formula)
      (key : String) : List Val → List Item → Bool
    | _, [] => true
    | seen, .mk id c :: items =>
      match S.objectOf id k with
      | none => false
      | some i =>
        match S.cellAt i key with
        | some (.known x) =>
          !seen.contains x && check S ((v, i) :: env) body true c &&
            checkWitnesses S env v k body key (x :: seen) items
        | _ => false

  /-- `at_least_false`'s excluded objects: each of the kind, with the body false. -/
  def checkExcluded (S : Snapshot) (env : Env) (v k : String) (body : Formula) :
      List Item → Bool
    | [] => true
    | .mk id c :: items =>
      match S.objectOf id k with
      | some i => check S ((v, i) :: env) body false c && checkExcluded S env v k body items
      | none => false

  /-- One certificate per operand, in order. -/
  def checkAll (S : Snapshot) (env : Env) : List Formula → Bool → List Cert → Bool
    | [], _, [] => true
    | p :: ps, b, c :: cs => check S env p b c && checkAll S env ps b cs
    | _, _, _ => false

  /-- One item per object of the domain, in its order, each with the body's value. -/
  def checkEach (S : Snapshot) (env : Env) (v : String) (body : Formula) (b : Bool) :
      List Nat → List Item → Bool
    | [], [] => true
    | i :: is, .mk id c :: items =>
      S.objects[i]?.map (·.id) == some id && check S ((v, i) :: env) body b c &&
        checkEach S env v body b is items
    | _, _ => false
end

end MaeVerify

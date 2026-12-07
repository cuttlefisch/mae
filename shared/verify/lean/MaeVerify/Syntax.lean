/-!
# Syntax (ADR-123 D3, D4)

The formula language and its certificates, shaped as `shared/verify/src/formula.rs` and
`cert.rs` shape them, so that one JSON file reads the same in both kernels.
-/

namespace MaeVerify

/-- A value: an integer, a boolean or a symbol. Integers are unbounded here; the kernel
treats a result outside 64 bits as unknown, as the Rust kernel does. -/
inductive Val where
  | int (n : Int)
  | bool (b : Bool)
  | sym (s : String)
  deriving DecidableEq, Repr

/-- An object reference: a bound variable, or an end of the edge a variable names. -/
inductive ObjRef where
  | var (v : String)
  | src (v : String)
  | dst (v : String)
  deriving DecidableEq, Repr

inductive Term where
  | int (n : Int)
  | bool (b : Bool)
  | sym (s : String)
  | instant
  | attr (of : ObjRef) (key : String)
  | add (a b : Term)
  | sub (a b : Term)
  deriving DecidableEq, Repr

mutual
  /-- A formula. `atLeast` and `noPath` carry their selectors as `Sel`. -/
  inductive Formula where
    | const (b : Bool)
    | eq (a b : Term)
    | lt (a b : Term)
    | le (a b : Term)
    | has (of : ObjRef) (key : String)
    | same (a b : ObjRef)
    | not (p : Formula)
    | and (ps : List Formula)
    | or (ps : List Formula)
    | implies (a b : Formula)
    | all (var kind : String) (body : Formula)
    | ex (var kind : String) (body : Formula)
    | atLeast (n : Nat) (var kind : String) (body : Formula) (key : String)
    | noPath (src dst : Sel) (rels : List String) (unlessSel : List Sel)

  /-- A selector: the objects of `kind` for which `body` holds with `var` bound. -/
  inductive Sel where
    | mk (var kind : String) (body : Formula)
end

mutual
  /-- A certificate (`cert.rs`). An `Item` is an object id and a sub-certificate. -/
  inductive Cert where
    | atom
    | not (p : Cert)
    | all (ps : List Cert)
    | pick (i : Nat) (p : Cert)
    | impLeft (p : Cert)
    | impRight (p : Cert)
    | impBoth (a b : Cert)
    | each (items : List Item)
    | witness (id : String) (p : Cert)
    | atLeastTrue (items : List Item)
    | atLeastFalse (excluded : List Item)
    | noPathTrue (inv : List String) (srcOut : List Item) (blocked : List Blocked)
        (dstOut : List Item)
    | noPathFalse (edges : List String) (src dst : Cert) (clear : List (List Cert))

  inductive Item where
    | mk (id : String) (p : Cert)

  /-- An object a `noPath` stops at, the `unless` selector (by index) that holds of it,
  and its certificate. -/
  inductive Blocked where
    | mk (id : String) (sel : Nat) (p : Cert)
end

end MaeVerify

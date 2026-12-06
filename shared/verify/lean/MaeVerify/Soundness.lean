import MaeVerify.Semantics

/-!
# Soundness (ADR-123 D5, T1)

If the kernel accepts a certificate that `φ` has value `b` on snapshot `S`, then `φ` has
value `b` in every completion of `S`.
-/

namespace MaeVerify

variable {S : Snapshot} {M : Model}

/-- A decided term value, as the complete model holds it. -/
def Tv.toOpt : Tv → Option Val
  | .v x => some x
  | _ => none

theorem resolve_sound (hc : Completes S M) {env : Env} :
    ∀ (o : ObjRef) (i : Nat), S.resolve env o = some i → M.resolve env o = some i := by
  intro o i h
  cases o with
  | var v => simpa [Snapshot.resolve, Model.resolve] using h
  | src v =>
    simp only [Snapshot.resolve, Option.bind_eq_some_iff, Option.map_eq_some_iff] at h
    obtain ⟨j, hj, e, ⟨ob, hob, he⟩, rfl⟩ := h
    obtain ⟨m, hm, hk⟩ := hc.keeps j ob hob
    simp [Model.resolve, hj, hm, hk.ends, he]
  | dst v =>
    simp only [Snapshot.resolve, Option.bind_eq_some_iff, Option.map_eq_some_iff] at h
    obtain ⟨j, hj, e, ⟨ob, hob, he⟩, rfl⟩ := h
    obtain ⟨m, hm, hk⟩ := hc.keeps j ob hob
    simp [Model.resolve, hj, hm, hk.ends, he]

/-- An attribute the snapshot decides reads the same in the completion. -/
theorem attr_sound (hc : Completes S M) {env : Env} {o : ObjRef} {k : String} {i : Nat}
    {ob : Obj} (hr : S.resolve env o = some i) (hob : S.objects[i]? = some ob) :
    (ob.cell k = .absent → (M.resolve env o).bind (fun i => M.objects[i]?.bind
      fun m => m.attrs k) = none) ∧
    (∀ x, ob.cell k = .known x → (M.resolve env o).bind (fun i => M.objects[i]?.bind
      fun m => m.attrs k) = some x) := by
  obtain ⟨m, hm, hk⟩ := hc.keeps i ob hob
  have hr' := resolve_sound hc o i hr
  refine ⟨fun h => ?_, fun x h => ?_⟩ <;> simp [hr', hm, hk.absent k, hk.known k, h]

/-- Checked arithmetic decides only what exact arithmetic gives. -/
theorem arith_toOpt {f : Int → Int → Int} {x y : Tv} {ox oy : Option Val}
    (hx : x ≠ .unknown → ox = x.toOpt) (hy : y ≠ .unknown → oy = y.toOpt)
    (h : arith f x y ≠ .unknown) :
    mArith f ox oy = (arith f x y).toOpt := by
  rcases x with _ | _ | (p | b | s) <;> rcases y with _ | _ | (q | c | u) <;>
    simp_all [arith, mArith, Tv.toOpt] <;> split <;> simp_all [Tv.toOpt]

theorem term_sound (hc : Completes S M) {env : Env} :
    ∀ (t : Term), S.term env t ≠ .unknown → M.term env t = (S.term env t).toOpt := by
  intro t
  induction t with
  | int n => simp [Snapshot.term, Model.term, Tv.toOpt]
  | bool b => simp [Snapshot.term, Model.term, Tv.toOpt]
  | sym s => simp [Snapshot.term, Model.term, Tv.toOpt]
  | instant => simp [Snapshot.term, Model.term, Tv.toOpt, hc.instant]
  | attr o k =>
    intro h
    simp only [Snapshot.term] at h ⊢
    cases hr : S.resolve env o with
    | none => simp [hr] at h
    | some i =>
      cases hob : S.objects[i]? with
      | none => simp [hr, hob] at h
      | some ob =>
        have ha := attr_sound (k := k) hc hr hob
        cases hcell : ob.cell k with
        | unknown => simp [hr, hob, hcell] at h
        | absent => simpa [Model.term, Tv.toOpt, hr, hob, hcell] using ha.1 hcell
        | known x => simpa [Model.term, Tv.toOpt, hr, hob, hcell] using ha.2 x hcell
  | add a b iha ihb =>
    intro h
    simp only [Snapshot.term, Model.term] at h ⊢
    exact arith_toOpt iha ihb h
  | sub a b iha ihb =>
    intro h
    simp only [Snapshot.term, Model.term] at h ⊢
    exact arith_toOpt iha ihb h

/-- An atom the snapshot decides has that value in every completion. -/
theorem atom_sound (hc : Completes S M) {env : Env} :
    ∀ (φ : Formula) (b : Bool), S.atom env φ = some b → M.eval env φ = b := by
  intro φ b h
  cases φ with
  | const c => simp_all [Snapshot.atom, Model.eval]
  | eq a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | xv <;> rcases y with _ | _ | yv <;> simp_all [Tv.toOpt] <;>
      exact (Bool.eq_iff_iff.mpr (by simp)).trans ha
  | lt a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | (xi | xb | xs) <;> rcases y with _ | _ | (yi | yb | ys) <;>
      simp_all [order, Tv.toOpt]
  | le a c =>
    have ha := term_sound (env := env) hc a
    have hb := term_sound (env := env) hc c
    simp only [Snapshot.atom] at h
    simp only [Model.eval]
    revert ha hb h
    generalize S.term env a = x
    generalize S.term env c = y
    intro ha hb h
    rcases x with _ | _ | (xi | xb | xs) <;> rcases y with _ | _ | (yi | yb | ys) <;>
      simp_all [order, Tv.toOpt]
  | has o k =>
    simp only [Snapshot.atom] at h
    cases hr : S.resolve env o with
    | none => simp [hr] at h
    | some i =>
      cases hob : S.objects[i]? with
      | none => simp [hr, hob] at h
      | some ob =>
        obtain ⟨m, hm, hk⟩ := hc.keeps i ob hob
        have hr' := resolve_sound hc o i hr
        cases hcell : ob.cell k with
        | unknown => simp [hr, hob, hcell] at h
        | absent => simp_all [Model.eval, hk.absent k hcell]
        | known x => simp_all [Model.eval, hk.known k x hcell]
  | same a c =>
    simp only [Snapshot.atom] at h
    cases hra : S.resolve env a with
    | none => simp [hra] at h
    | some i =>
      cases hrc : S.resolve env c with
      | none => simp [hra, hrc] at h
      | some j =>
        simp only [hra, hrc, Option.some.injEq] at h
        rw [← h]
        simp only [Model.eval, resolve_sound hc a i hra, resolve_sound hc c j hrc]
        exact Bool.eq_iff_iff.mpr (by simp)
  | not _ | and _ | or _ | implies _ _ | all _ _ _ | ex _ _ _ | atLeast _ _ _ _ _
  | noPath _ _ _ _ => simp [Snapshot.atom] at h

theorem evalForall_iff {env : Env} {v : String} {body : Formula} :
    ∀ (is : List Nat), M.evalForall env v body is = true ↔
      ∀ i ∈ is, M.eval ((v, i) :: env) body = true
  | [] => by simp [Model.evalForall]
  | i :: is => by simp [Model.evalForall, evalForall_iff is]

theorem evalExists_iff {env : Env} {v : String} {body : Formula} :
    ∀ (is : List Nat), M.evalExists env v body is = true ↔
      ∃ i ∈ is, M.eval ((v, i) :: env) body = true
  | [] => by simp [Model.evalExists]
  | i :: is => by simp [Model.evalExists, evalExists_iff is]

theorem evalAll_iff {env : Env} :
    ∀ (ps : List Formula), M.evalAll env ps = true ↔ ∀ p ∈ ps, M.eval env p = true
  | [] => by simp [Model.evalAll]
  | p :: ps => by simp [Model.evalAll, evalAll_iff ps]

theorem evalAny_iff {env : Env} :
    ∀ (ps : List Formula), M.evalAny env ps = true ↔ ∃ p ∈ ps, M.eval env p = true
  | [] => by simp [Model.evalAny]
  | p :: ps => by simp [Model.evalAny, evalAny_iff ps]

/-- Every snapshot object is in the completion, at the same index. -/
theorem length_le (hc : Completes S M) : S.objects.length ≤ M.objects.length := by
  cases h : S.objects.length with
  | zero => exact Nat.zero_le _
  | succ n =>
    have hs : S.objects[n]? = some S.objects[n] := by
      simp [List.getElem?_eq_getElem (show n < S.objects.length by omega)]
    obtain ⟨m, hm, _⟩ := hc.keeps n _ hs
    have := (List.getElem?_eq_some_iff.mp hm).1
    omega

theorem filter_range_tail (p : Nat → Bool) (n : Nat) (h : ∀ i, n ≤ i → p i = false) :
    ∀ d, (List.range (n + d)).filter p = (List.range n).filter p
  | 0 => rfl
  | d + 1 => by
    rw [← Nat.add_assoc, List.range_succ, List.filter_append, filter_range_tail p n h d]
    simp [h (n + d) (by omega)]

/-- A kind whose closure claim is accepted has the same objects in every completion. -/
theorem ofKind_closed (hc : Completes S M) {k : String} (hk : S.closedOk k = true) :
    M.ofKind k = S.ofKind k := by
  have hle := length_le hc
  have kinds : ∀ i : Nat, (M.objects[i]?.map (fun m : MObj => m.kind) == some k) =
      (S.objects[i]?.map (fun o : Obj => o.kind) == some k) := by
    intro i
    cases hs : S.objects[i]? with
    | some o =>
      obtain ⟨m, hm, hkeep⟩ := hc.keeps i o hs
      simp [hm, hkeep.kind]
    | none =>
      cases hm : M.objects[i]? with
      | none => rfl
      | some m =>
        have hi : S.objects.length ≤ i := by
          rcases Nat.lt_or_ge i S.objects.length with h | h
          · simp [List.getElem?_eq_getElem h] at hs
          · exact h
        have hx := hc.extra i m hi hm
        simp only [Option.map_some, Option.map_none]
        cases hmk : (m.kind == k) with
        | false => simp_all
        | true =>
          have : m.kind = k := by simpa using hmk
          rw [this, hk] at hx
          exact absurd hx (by simp)
  obtain ⟨d, hd⟩ := Nat.exists_eq_add_of_le hle
  unfold Model.ofKind Snapshot.ofKind
  rw [hd, List.filter_congr (fun i _ => kinds i)]
  apply filter_range_tail
  intro i hi
  simp [List.getElem?_eq_none hi]

/-- The object `objectOf` finds is of the kind asked, in every completion too. -/
theorem objectOf_mem (hc : Completes S M) {id k : String} {i : Nat}
    (h : S.objectOf id k = some i) : i ∈ M.ofKind k := by
  have hp := List.find?_some h
  obtain ⟨o, ho, hpo⟩ : ∃ o, S.objects[i]? = some o ∧ o.kind = k := by
    cases hs : S.objects[i]? with
    | none => simp [hs] at hp
    | some o => simp [hs] at hp; exact ⟨o, rfl, hp.2⟩
  obtain ⟨m, hm, hkeep⟩ := hc.keeps i o ho
  unfold Model.ofKind
  simp only [List.mem_filter, List.mem_range]
  exact ⟨(List.getElem?_eq_some_iff.mp hm).1, by simp [hm, hkeep.kind, hpo]⟩

/-- **T1, stage 1.** A certificate the kernel accepts gives the formula that value in
every completion of the snapshot: connectives and the quantifiers. -/
theorem check_sound (hc : Completes S M) (env : Env) (φ : Formula) (b : Bool) (c : Cert)
    (h : check S env φ b c = true) : M.eval env φ = b := by
  revert h
  apply check.induct S
    (motive_1 := fun env φ b c => check S env φ b c = true → M.eval env φ = b)
    (motive_2 := fun env v body b dom items => checkEach S env v body b dom items = true →
      ∀ i ∈ dom, M.eval ((v, i) :: env) body = b)
    (motive_3 := fun env ps b cs => checkAll S env ps b cs = true →
      (b = true → M.evalAll env ps = true) ∧ (b = false → M.evalAny env ps = false))
  -- atom
  · intro env φ b h
    simp only [check, Bool.and_eq_true, beq_iff_eq] at h
    exact atom_sound hc φ b h.2
  -- not
  · intro env p b c ih h
    simp only [check] at h
    simp [Model.eval, ih h]
  -- and, all true
  · intro env ps cs ih h
    simp only [check] at h
    simpa [Model.eval] using (ih h).1 rfl
  -- or, all false
  · intro env ps cs ih h
    simp only [check] at h
    simpa [Model.eval] using (ih h).2 rfl
  -- and, pick false
  · intro env ps i c p hp ih h
    simp only [check, hp] at h
    have hf := ih h
    simp only [Model.eval]
    cases hx : M.evalAll env ps with
    | false => rfl
    | true =>
      have := (evalAll_iff ps).mp hx p (List.mem_of_getElem? hp)
      simp_all
  · intro env ps i c hp h
    simp [check, hp] at h
  -- or, pick true
  · intro env ps i c p hp ih h
    simp only [check, hp] at h
    simp only [Model.eval]
    exact (evalAny_iff ps).mpr ⟨p, List.mem_of_getElem? hp, ih h⟩
  · intro env ps i c hp h
    simp [check, hp] at h
  -- implies
  · intro env a b c ih h
    simp only [check] at h
    simp [Model.eval, ih h]
  · intro env a b c ih h
    simp only [check] at h
    simp [Model.eval, ih h]
  · intro env a b ca cb iha ihb h
    simp only [check, Bool.and_eq_true] at h
    simp [Model.eval, iha h.1, ihb h.2]
  -- all, each true
  · intro env v k body items ih h
    simp only [check, Bool.and_eq_true] at h
    simp only [Model.eval, ofKind_closed hc h.1]
    exact (evalForall_iff _).mpr (ih h.2)
  -- ex, each false
  · intro env v k body items ih h
    simp only [check, Bool.and_eq_true] at h
    simp only [Model.eval, ofKind_closed hc h.1]
    cases hx : M.evalExists env v body (S.ofKind k) with
    | false => rfl
    | true =>
      obtain ⟨i, hi, he⟩ := (evalExists_iff _).mp hx
      simp [ih h.2 i hi] at he
  -- all, witness false
  · intro env v k body id c i hi ih h
    simp only [check, hi] at h
    simp only [Model.eval]
    cases hx : M.evalForall env v body (M.ofKind k) with
    | false => rfl
    | true =>
      have := (evalForall_iff _).mp hx i (objectOf_mem hc hi)
      simp [ih h] at this
  · intro env v k body id c hi h
    simp [check, hi] at h
  -- ex, witness true
  · intro env v k body id c i hi ih h
    simp only [check, hi] at h
    simp only [Model.eval]
    exact (evalExists_iff _).mpr ⟨i, objectOf_mem hc hi, ih h⟩
  · intro env v k body id c hi h
    simp [check, hi] at h
  -- every other certificate is refused
  · intro t env x b n1 n2 n3 n4 n5 n6 n7 n8 n9 n10 n11 n12 n13 h
    unfold check at h
    split at h <;> first | (simp at h; done) | (exfalso; solve_by_elim)
  -- checkAll
  · intro env b h
    simp [Model.evalAll, Model.evalAny]
  · intro env p ps b c cs ih1 ih3 h
    simp only [checkAll, Bool.and_eq_true] at h
    have e := ih1 h.1
    have ⟨a1, a2⟩ := ih3 h.2
    constructor <;> intro hb <;> subst hb <;> simp_all [Model.evalAll, Model.evalAny]
  · intro t env x b n1 n2 h
    unfold checkAll at h
    split at h <;> first | (simp at h; done) | (exfalso; solve_by_elim)
  -- checkEach
  · intro env v body b h i hi
    simp at hi
  · intro env v body b i is id c items ih1 ih2 h j hj
    simp only [checkEach, Bool.and_eq_true] at h
    rcases List.mem_cons.mp hj with rfl | hj
    · exact ih1 h.1.2
    · exact ih2 h.2 j hj
  · intro t env v body b x n1 n2 h
    unfold checkEach at h
    split at h <;> first | (simp at h; done) | (exfalso; solve_by_elim)

end MaeVerify

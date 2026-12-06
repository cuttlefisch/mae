import MaeVerify.Reach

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

/-! ## Distinct counts (stage 2) -/

theorem nodup_eraseDups {α : Type} [BEq α] [LawfulBEq α] : ∀ (l : List α), l.eraseDups.Nodup
  | [] => by simp
  | a :: as => by
    rw [List.eraseDups_cons, List.nodup_cons]
    have : (as.filter fun b => !b == a).length < as.length + 1 :=
      Nat.lt_add_one_of_le (List.length_filter_le _ _)
    exact ⟨by simp [List.mem_eraseDups], nodup_eraseDups _⟩
  termination_by l => l.length

theorem eraseDups_length_le {α : Type} [BEq α] [LawfulBEq α] (l : List α) :
    l.eraseDups.length ≤ l.length :=
  (nodup_eraseDups l).length_le_of_subset (by intro x hx; exact List.mem_eraseDups.mp hx)

/-- `n` distinct values, all among `ys`, are at most `ys`'s distinct count. -/
theorem length_le_distinct {α : Type} [BEq α] [LawfulBEq α] {xs ys : List α} (hx : xs.Nodup)
    (h : ∀ x ∈ xs, x ∈ ys) : xs.length ≤ ys.eraseDups.length :=
  hx.length_le_of_subset (by intro x hm; exact List.mem_eraseDups.mpr (h x hm))

theorem distinct_mono {α : Type} [BEq α] [LawfulBEq α] {xs ys : List α}
    (h : ∀ x ∈ xs, x ∈ ys) : xs.eraseDups.length ≤ ys.eraseDups.length :=
  length_le_distinct (nodup_eraseDups xs) (fun x hm => h x (List.mem_eraseDups.mp hm))

theorem distinct_append_le {α : Type} [BEq α] [LawfulBEq α] (xs ys : List α) :
    (xs ++ ys).eraseDups.length ≤ xs.eraseDups.length + ys.length := by
  rw [List.eraseDups_append, List.length_append]
  have h1 := eraseDups_length_le (ys.removeAll xs)
  have h2 : (ys.removeAll xs).length ≤ ys.length := by
    simp only [List.removeAll]; exact List.length_filter_le _ _
  omega

theorem filterMap_length_le_countP {α β : Type} {f : α → Option β} {p : α → Bool} :
    ∀ (l : List α), (∀ i ∈ l, (f i).isSome → p i = true) → (l.filterMap f).length ≤ l.countP p
  | [], _ => by simp
  | i :: l, h => by
    have ih := filterMap_length_le_countP l (fun j hj => h j (List.mem_cons_of_mem _ hj))
    rw [List.filterMap_cons, List.countP_cons]
    cases hf : f i with
    | none => simp only; omega
    | some y =>
      have := h i (List.mem_cons_self ..) (by simp [hf])
      simp [this]; omega

theorem keysWhere_cons {env : Env} {v : String} {body : Formula} {key : String} {i : Nat}
    {is : List Nat} : M.keysWhere env v body key (i :: is) =
      (if M.eval ((v, i) :: env) body = true then
        (M.objects[i]?.bind fun ob => ob.attrs key).toList else []) ++
      M.keysWhere env v body key is := by
  rw [Model.keysWhere]
  by_cases he : M.eval ((v, i) :: env) body = true
  · simp only [he, ite_true]
    cases hb : (M.objects[i]?.bind fun ob => ob.attrs key) <;> simp
  · simp [he]

theorem mem_keysWhere {env : Env} {v : String} {body : Formula} {key : String} {x : Val} :
    ∀ (is : List Nat), x ∈ M.keysWhere env v body key is ↔
      ∃ i ∈ is, M.eval ((v, i) :: env) body = true ∧
        (M.objects[i]?.bind fun ob => ob.attrs key) = some x
  | [] => by simp [Model.keysWhere]
  | i :: is => by
    rw [keysWhere_cons, List.mem_append, mem_keysWhere is]
    by_cases he : M.eval ((v, i) :: env) body = true
    · cases hb : (M.objects[i]?.bind fun ob => ob.attrs key) with
      | none => simp [he, hb]
      | some y =>
        simp only [he, ite_true, Option.toList_some, List.mem_singleton]
        constructor
        · rintro (rfl | ⟨j, hj, he', hb'⟩)
          · exact ⟨i, List.mem_cons_self .., he, hb⟩
          · exact ⟨j, List.mem_cons_of_mem _ hj, he', hb'⟩
        · rintro ⟨j, hj, he', hb'⟩
          rcases List.mem_cons.mp hj with rfl | hj
          · rw [hb] at hb'; exact Or.inl (Option.some.inj hb').symm
          · exact Or.inr ⟨j, hj, he', hb'⟩
    · simp [he]

/-- A known cell is that value in every completion. -/
theorem cellAt_known (hc : Completes S M) {i : Nat} {key : String} {x : Val}
    (h : S.cellAt i key = some (.known x)) :
    (M.objects[i]?.bind fun ob => ob.attrs key) = some x := by
  unfold Snapshot.cellAt at h
  cases hs : S.objects[i]? with
  | none => simp [hs] at h
  | some o =>
    simp only [hs, Option.map_some, Option.some.injEq] at h
    obtain ⟨m, hm, hk⟩ := hc.keeps i o hs
    simp [hm, hk.known key x h]

/-- A known-absent cell is absent in every completion. -/
theorem cellAt_absent (hc : Completes S M) {i : Nat} {key : String}
    (h : S.cellAt i key = some .absent) :
    (M.objects[i]?.bind fun ob => ob.attrs key) = none := by
  unfold Snapshot.cellAt at h
  cases hs : S.objects[i]? with
  | none => simp [hs] at h
  | some o =>
    simp only [hs, Option.map_some, Option.some.injEq] at h
    obtain ⟨m, hm, hk⟩ := hc.keeps i o hs
    simp [hm, hk.absent key h]

/-- Every object of a kind has a cell for every key. -/
theorem cellAt_ofKind {k : String} {i : Nat} (h : i ∈ S.ofKind k) (key : String) :
    ∃ cl, S.cellAt i key = some cl := by
  unfold Snapshot.ofKind at h
  simp only [List.mem_filter, List.mem_range] at h
  exact ⟨S.objects[i].cell key, by simp [Snapshot.cellAt, List.getElem?_eq_getElem h.1]⟩

/-! ## `noPath` (stage 3) -/

theorem evalSel_eq (env : Env) (s : Sel) (i : Nat) :
    M.evalSel env s i = (M.kindIs i s.kind && M.eval ((s.var, i) :: env) s.body) := by
  cases s; simp [Model.evalSel, Sel.kind, Sel.var, Sel.body]

theorem evalSels_iff (env : Env) (i : Nat) : ∀ (us : List Sel),
    M.evalSels env us i = true ↔ ∃ s ∈ us, M.evalSel env s i = true
  | [] => by simp [Model.evalSels]
  | s :: ss => by simp [Model.evalSels, evalSels_iff env i ss]

theorem kindIs_lt {i : Nat} {k : String} (h : S.kindIs i k = true) : i < S.objects.length := by
  unfold Snapshot.kindIs at h
  rcases Nat.lt_or_ge i S.objects.length with hi | hi
  · exact hi
  · simp [List.getElem?_eq_none hi] at h

theorem kindIs_keep (hc : Completes S M) {i : Nat} (hi : i < S.objects.length) (k : String) :
    M.kindIs i k = S.kindIs i k := by
  obtain ⟨m, hm, hk⟩ := hc.keeps i S.objects[i] (List.getElem?_eq_getElem hi)
  simp [Model.kindIs, Snapshot.kindIs, hm, hk.kind, List.getElem?_eq_getElem hi]

theorem mem_ofKind_iff {i : Nat} {k : String} : i ∈ S.ofKind k ↔ S.kindIs i k = true := by
  unfold Snapshot.ofKind
  simp only [List.mem_filter, List.mem_range]
  exact ⟨fun h => h.2, fun h => ⟨kindIs_lt h, h⟩⟩

theorem lookup_lt {id : String} {i : Nat} (h : S.lookup id = some i) : i < S.objects.length :=
  List.mem_range.mp (List.mem_of_find?_eq_some h)

theorem members_lt {inv : List String} {i : Nat} (h : i ∈ S.members inv) :
    i < S.objects.length := by
  obtain ⟨id, _, hl⟩ := List.mem_filterMap.mp h
  exact lookup_lt hl

theorem mem_relEdges {rels : List String} {e : Nat} :
    e ∈ S.relEdges rels ↔ ∃ r ∈ rels, S.kindIs e r = true := by
  simp [Snapshot.relEdges, List.mem_flatMap, mem_ofKind_iff]

theorem endsAt_lt {e a b : Nat} (h : S.endsAt e = some (a, b)) : e < S.objects.length := by
  unfold Snapshot.endsAt at h
  rcases Nat.lt_or_ge e S.objects.length with he | he
  · exact he
  · simp [List.getElem?_eq_none he] at h

/-- With every relation kind closed, a completion's edges are the snapshot's. -/
theorem edge_of_model (hc : Completes S M) {rels : List String}
    (hclosed : ∀ r ∈ rels, S.closedOk r = true) {e : MObj} (he : e ∈ M.objects)
    (hk : rels.contains e.kind = true) {a b : Nat} (hends : e.ends = some (a, b)) :
    ∃ j ∈ S.relEdges rels, S.endsAt j = some (a, b) := by
  obtain ⟨j, hj⟩ := List.mem_iff_getElem?.mp he
  rcases Nat.lt_or_ge j S.objects.length with hjl | hjl
  · obtain ⟨m, hm, hkeep⟩ := hc.keeps j S.objects[j] (List.getElem?_eq_getElem hjl)
    rw [hj] at hm
    cases hm
    refine ⟨j, mem_relEdges.mpr ⟨e.kind, by simpa using hk, ?_⟩, ?_⟩
    · simp [Snapshot.kindIs, List.getElem?_eq_getElem hjl, hkeep.kind]
    · simp [Snapshot.endsAt, List.getElem?_eq_getElem hjl, ← hkeep.ends, hends]
  · have := hc.extra j e hjl hj
    rw [hclosed e.kind (by simpa using hk)] at this
    cases this

/-- A property every edge carries from a source or a holder to its unblocked end holds of
every entered object. -/
theorem entered_inv (hc : Completes S M) {rels : List String} {isSrc blocked : Nat → Bool}
    (hclosed : ∀ r ∈ rels, S.closedOk r = true) (P : Nat → Prop)
    (hstep : ∀ j a b, j ∈ S.relEdges rels → S.endsAt j = some (a, b) →
      (isSrc a = true ∨ P a) → blocked b = false → P b) :
    ∀ n, ∀ b ∈ entered M rels isSrc blocked n, P b
  | 0, b, h => by simp [entered] at h
  | n + 1, b, h => by
    have ih := entered_inv hc hclosed P hstep n
    obtain ⟨_, h⟩ := mem_entered_succ.mp h
    simp only [Bool.or_eq_true] at h
    rcases h with h | h
    · exact ih b (by simpa using h)
    · unfold enters at h
      obtain ⟨e, he, h⟩ := List.any_eq_true.mp h
      simp only [Bool.and_eq_true] at h
      obtain ⟨hk, h⟩ := h
      cases hends : e.ends with
      | none => simp [hends] at h
      | some ab =>
        obtain ⟨a, b'⟩ := ab
        simp only [hends, Bool.and_eq_true, beq_iff_eq, Bool.or_eq_true,
          Bool.not_eq_true'] at h
        obtain ⟨⟨hb, hsrc⟩, hbl⟩ := h
        obtain ⟨j, hj, hje⟩ := edge_of_model hc hclosed he hk hends
        rw [hb] at hje
        refine hstep j a b hj hje ?_ hbl
        rcases hsrc with hs | hs
        · exact Or.inl hs
        · exact Or.inr (ih a (by simpa using hs))

/-- One `rels` edge of the snapshot after another. -/
def Chain (S : Snapshot) (rels : List String) : Nat → List Nat → Prop
  | _, [] => True
  | p, b :: bs => (∃ j ∈ S.relEdges rels, S.endsAt j = some (p, b)) ∧ Chain S rels b bs

theorem pathFrom_chain {rels : List String} :
    ∀ (p : Nat) (ids : List String) (xs : List Nat),
      S.pathFrom rels p ids = some xs → Chain S rels p xs
  | p, [], xs, h => by
    simp only [Snapshot.pathFrom, Option.some.injEq] at h
    subst h; trivial
  | p, id :: ids, xs, h => by
    unfold Snapshot.pathFrom at h
    cases hl : S.lookup id with
    | none => simp [hl] at h
    | some e =>
      cases hr : rels.any (fun r => S.kindIs e r) with
      | false => simp [hl, hr] at h
      | true =>
        cases he : S.endsAt e with
        | none => simp [hl, hr, he] at h
        | some ab =>
          obtain ⟨a, b⟩ := ab
          by_cases hap : a = p
          · subst hap
            simp only [hl, hr, he, beq_self_eq_true, ↓reduceIte, Option.map_eq_some_iff] at h
            obtain ⟨rest, hrest, rfl⟩ := h
            obtain ⟨r, hrm, hrk⟩ := List.any_eq_true.mp hr
            exact ⟨⟨e, mem_relEdges.mpr ⟨r, hrm, hrk⟩, he⟩, pathFrom_chain b ids rest hrest⟩
          · simp [hl, hr, he, hap] at h

theorem pathNodes_chain {rels : List String} {edges : List String} {x0 : Nat} {xs : List Nat}
    (h : S.pathNodes rels edges = some (x0, xs)) : Chain S rels x0 xs := by
  cases edges with
  | nil => simp [Snapshot.pathNodes] at h
  | cons id ids =>
    unfold Snapshot.pathNodes at h
    cases hl : S.lookup id with
    | none => simp [hl] at h
    | some e =>
      cases hr : rels.any (fun r => S.kindIs e r) with
      | false => simp [hl, hr] at h
      | true =>
        cases he : S.endsAt e with
        | none => simp [hl, hr, he] at h
        | some ab =>
          obtain ⟨a, b⟩ := ab
          simp only [hl, hr, he, ite_true, Option.map_eq_some_iff, Prod.mk.injEq] at h
          obtain ⟨rest, hrest, rfl, rfl⟩ := h
          obtain ⟨r, hrm, hrk⟩ := List.any_eq_true.mp hr
          exact ⟨⟨e, mem_relEdges.mpr ⟨r, hrm, hrk⟩, he⟩, pathFrom_chain b ids rest hrest⟩

theorem chain_lt (hw : S.Wf) {rels : List String} :
    ∀ (p : Nat) (xs : List Nat), Chain S rels p xs → ∀ b ∈ xs, b < S.objects.length
  | _, [], _, b, hb => by simp at hb
  | p, x :: xs, ⟨⟨j, _, hje⟩, hch⟩, b, hb => by
    rcases List.mem_cons.mp hb with rfl | hb
    · exact (hw j p b hje).2
    · exact chain_lt hw x xs hch b hb

/-- Each object of a chain from a source or an entered object, none blocked, is entered. -/
theorem chain_entered (hc : Completes S M) (hw : S.Wf) {rels : List String}
    {isSrc blocked : Nat → Bool} :
    ∀ (p : Nat) (xs : List Nat) (k : Nat), Chain S rels p xs →
      (isSrc p = true ∨ p ∈ entered M rels isSrc blocked k) →
      (∀ b ∈ xs, blocked b = false) →
      ∀ x, xs.getLast? = some x → x ∈ entered M rels isSrc blocked (k + xs.length)
  | _, [], _, _, _, _, x, hx => by simp at hx
  | p, b :: bs, k, ⟨⟨j, hj, hje⟩, hch⟩, hp, hbl, x, hx => by
    have hjl := endsAt_lt hje
    have hb : b ∈ entered M rels isSrc blocked (k + 1) := by
      obtain ⟨m, hm, hkeep⟩ := hc.keeps j S.objects[j] (List.getElem?_eq_getElem hjl)
      refine mem_entered_succ.mpr ⟨Nat.lt_of_lt_of_le (hw j p b hje).2 (length_le hc), ?_⟩
      simp only [Bool.or_eq_true]
      right
      unfold enters
      refine List.any_eq_true.mpr ⟨m, List.mem_of_getElem? hm, ?_⟩
      obtain ⟨r, hrm, hrk⟩ := mem_relEdges.mp hj
      have hmk : m.kind = r := by
        simp [Snapshot.kindIs, List.getElem?_eq_getElem hjl] at hrk
        rw [hkeep.kind, hrk]
      have hme : m.ends = some (p, b) := by
        simp [Snapshot.endsAt, List.getElem?_eq_getElem hjl] at hje
        rw [hkeep.ends, hje]
      simpa [hmk, hrm, hme, hbl b (List.mem_cons_self ..)] using hp
    cases bs with
    | nil =>
      simp only [List.getLast?_singleton, Option.some.injEq] at hx
      subst hx
      simpa using hb
    | cons b2 bs2 =>
      have := chain_entered hc hw b (b2 :: bs2) (k + 1) hch (Or.inr hb)
        (fun y hy => hbl y (List.mem_cons_of_mem _ hy)) x (by simpa [List.getLast?_cons_cons] using hx)
      simpa [Nat.add_assoc, Nat.add_comm, Nat.add_left_comm] using this

/-- **T1.** A certificate the kernel accepts gives the formula that value in every completion
of a well-formed snapshot. -/
theorem check_sound (hc : Completes S M) (hw : S.Wf) (env : Env) (φ : Formula) (b : Bool)
    (c : Cert) (h : check S env φ b c = true) : M.eval env φ = b := by
  revert h
  apply check.induct S
    (motive_1 := fun env φ b c => check S env φ b c = true → M.eval env φ = b)
    (motive_2 := fun env us bs cls => checkClears S env us bs cls = true →
      ∀ b ∈ bs, ∀ s ∈ us, S.kindIs b s.kind = true → M.eval ((s.var, b) :: env) s.body = false)
    (motive_3 := fun env ss b cs => checkSels S env ss b cs = true →
      ∀ s ∈ ss, M.eval ((s.var, b) :: env) s.body = false)
    (motive_4 := fun env us targets bs => checkBlocked S env us targets bs = true →
      ∀ b ∈ targets, S.isBlockedId bs b = true → M.evalSels env us b = true)
    (motive_5 := fun env s b targets items => checkOut S env s b targets items = true →
      ∀ i ∈ targets, S.covered items i = true → M.eval ((s.var, i) :: env) s.body = b)
    (motive_6 := fun env v k body excluded => checkExcluded S env v k body excluded = true →
      ∀ i ∈ S.excludedIdx k excluded, M.eval ((v, i) :: env) body = false)
    (motive_7 := fun env v k body key seen items =>
      checkWitnesses S env v k body key seen items = true → seen.Nodup →
      (∀ x ∈ seen, x ∈ M.keysWhere env v body key (M.ofKind k)) →
      ∃ out : List Val, out.Nodup ∧ out.length = seen.length + items.length ∧
        ∀ x ∈ out, x ∈ M.keysWhere env v body key (M.ofKind k))
    (motive_8 := fun env v body b dom items => checkEach S env v body b dom items = true →
      ∀ i ∈ dom, M.eval ((v, i) :: env) body = b)
    (motive_9 := fun env ps b cs => checkAll S env ps b cs = true →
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
  -- at-least true: n distinct present keys among objects with the body true
  · intro env n v k body key items ih h
    simp only [check, Bool.and_eq_true, beq_iff_eq] at h
    obtain ⟨out, hnd, hlen, hsub⟩ := ih h.2 List.nodup_nil (by simp)
    simp only [Model.eval, decide_eq_true_eq]
    have := length_le_distinct hnd hsub
    simp at hlen
    omega
  -- at-least false: the kind closed, and fewer than n distinct keys can remain
  · intro env n v k body key excluded ih h
    simp only [check, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨hk, hex⟩, hlt⟩ := h
    simp only [Model.eval, ofKind_closed hc hk, decide_eq_false_iff_not, Nat.not_le]
    refine Nat.lt_of_le_of_lt ?_ hlt
    let out := S.excludedIdx k excluded
    let rest := (S.ofKind k).filter fun i => !out.contains i
    let known := rest.filterMap fun i => match S.cellAt i key with
      | some (.known x) => some x
      | _ => none
    let unk := rest.filterMap fun i =>
      if S.cellAt i key = some .unknown then (M.objects[i]?.bind fun ob => ob.attrs key)
      else none
    have hsub : ∀ x ∈ M.keysWhere env v body key (S.ofKind k), x ∈ known ++ unk := by
      intro x hx
      obtain ⟨i, hi, he, hb⟩ := (mem_keysWhere _).mp hx
      have hin : i ∈ rest := by
        refine List.mem_filter.mpr ⟨hi, ?_⟩
        cases hc' : out.contains i with
        | false => rfl
        | true =>
          have := ih hex i (by simpa [out] using hc')
          simp [he] at this
      obtain ⟨cl, hcl⟩ := cellAt_ofKind hi key
      cases cl with
      | known y =>
        have := cellAt_known hc hcl
        rw [hb] at this
        cases this
        exact List.mem_append_left _ (List.mem_filterMap.mpr ⟨i, hin, by simp [hcl]⟩)
      | absent =>
        have := cellAt_absent hc hcl
        rw [hb] at this
        cases this
      | unknown =>
        exact List.mem_append_right _ (List.mem_filterMap.mpr ⟨i, hin, by simp [hcl, hb]⟩)
    have h1 := distinct_mono hsub
    have h2 := distinct_append_le known unk
    have h3 : unk.length ≤ rest.countP fun i => S.cellAt i key == some .unknown := by
      apply filterMap_length_le_countP
      intro i _ hs
      by_cases hu : S.cellAt i key = some .unknown
      · simp [hu]
      · simp [hu] at hs
    show _ ≤ known.eraseDups.length + rest.countP fun i => S.cellAt i key == some .unknown
    omega
  -- no-path true: an invariant closed under the edges (ADR-123 D4)
  · intro env src dst rels us inv srcOut blocked dstOut ihs ihb ihd h
    simp only [check, Bool.and_eq_true] at h
    obtain ⟨⟨⟨⟨hrels, hshape⟩, hso⟩, hbo⟩, hdo⟩ := h
    have hclosed : ∀ r ∈ rels, S.closedOk r = true := fun r hr => List.all_eq_true.mp hrels r hr
    simp only [Snapshot.noPathShape, Bool.and_eq_true] at hshape
    obtain ⟨⟨⟨⟨⟨⟨_, _⟩, _⟩, _⟩, _⟩, hcov⟩, hreach⟩ := hshape
    have hinv := entered_inv hc hclosed (isSrc := fun a => M.evalSel env src a)
      (blocked := fun b => M.evalSels env us b)
      (fun b => b ∈ S.members inv ∧ b ∈ S.reached rels inv ∧ S.isBlockedId blocked b = false)
      (by
        intro j a b hj hje hsrc hbl
        have ha : a ∈ S.members inv := by
          rcases hsrc with hs | hp
          · apply Classical.byContradiction
            intro hna
            have hal := (hw j a b hje).1
            rw [evalSel_eq, Bool.and_eq_true, kindIs_keep hc hal] at hs
            have hout : a ∈ S.outside src inv :=
              List.mem_filter.mpr ⟨mem_ofKind_iff.mpr hs.1, by simpa using hna⟩
            have := ihs hso a hout (List.all_eq_true.mp hcov a hout)
            rw [this] at hs
            cases hs.2
          · exact hp.1
        have hbr : b ∈ S.reached rels inv :=
          List.mem_filterMap.mpr ⟨j, hj, by simp [hje, ha]⟩
        have hr := List.all_eq_true.mp hreach b hbr
        cases hx : S.isBlockedId blocked b with
        | true =>
          have := ihb hbo b hbr hx
          rw [this] at hbl
          cases hbl
        | false =>
          simp only [hx, Bool.false_or, Bool.and_eq_true] at hr
          exact ⟨by simpa using hr.1, hbr, rfl⟩)
    simp only [Model.eval, Bool.not_eq_true', List.any_eq_false]
    intro b hb hd
    obtain ⟨hm, hr, hnb⟩ := hinv _ b hb
    rw [evalSel_eq, Bool.and_eq_true, kindIs_keep hc (members_lt hm)] at hd
    have hdr : b ∈ S.dstReached dst rels inv blocked :=
      List.mem_filter.mpr ⟨hr, by simp [hnb, hd.1]⟩
    have hcd : S.covered dstOut b = true := by
      have := List.all_eq_true.mp hreach b hr
      simp only [hnb, hd.1, Bool.false_or, Bool.not_true, Bool.and_eq_true] at this
      exact this.2
    have := ihd hdo b hdr hcd
    rw [this] at hd
    cases hd.2
  -- no-path false: a path whose ends are a source and a destination
  · intro env src dst rels us edges cs cd clear x0 xs hpn xn hlast ihc ihs ihd h
    simp only [check, hpn, hlast, Bool.and_eq_true] at h
    obtain ⟨⟨⟨⟨hk0, hkn⟩, hcl⟩, hcs⟩, hcd⟩ := h
    have hch := pathNodes_chain hpn
    have hsrc : M.evalSel env src x0 = true := by
      rw [evalSel_eq, kindIs_keep hc (kindIs_lt hk0), hk0, ihs hcs]; rfl
    have hnb : ∀ b ∈ xs, M.evalSels env us b = false := by
      intro b hb
      cases hx : M.evalSels env us b with
      | false => rfl
      | true =>
        obtain ⟨s, hs, hsel⟩ := (evalSels_iff env b us).mp hx
        rw [evalSel_eq, Bool.and_eq_true, kindIs_keep hc (chain_lt hw x0 xs hch b hb)] at hsel
        have := ihc hcl b hb s hs hsel.1
        rw [this] at hsel
        cases hsel.2
    have hreach := chain_entered hc hw (isSrc := fun a => M.evalSel env src a)
      (blocked := fun b => M.evalSels env us b) x0 xs 0 hch (Or.inl hsrc) hnb xn hlast
    simp only [Model.eval, Bool.not_eq_false', List.any_eq_true]
    exact ⟨xn, entered_stable hreach,
      by rw [evalSel_eq, kindIs_keep hc (kindIs_lt hkn), hkn, ihd hcd]; rfl⟩
  · intro env src dst rels us edges cs cd clear x0 xs hpn hlast h
    simp [check, hpn, hlast] at h
  · intro env src dst rels us edges cs cd clear hpn h
    simp [check, hpn] at h
  -- every other certificate is refused
  · intro t env x b
    intros
    rename_i h
    unfold check at h
    split at h <;> first | (simp at h; done) | (exfalso; solve_by_elim)
  -- checkSels
  · intro env x h s hs
    simp at hs
  · intro env s ss b c cs ih1 ih3 h s' hs'
    simp only [checkSels, Bool.and_eq_true] at h
    rcases List.mem_cons.mp hs' with rfl | hs'
    · exact ih1 h.1
    · exact ih3 h.2 s' hs'
  · intro t env x b n1 n2 h
    unfold checkSels at h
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
  -- checkOut
  · intro env s b targets h i hi hcov
    unfold Snapshot.covered at hcov
    split at hcov <;> simp at hcov
  · intro env s b targets id c items ih1 ih2 h i hi hcov
    simp only [checkOut, Bool.and_eq_true, List.all_eq_true] at h
    cases hid : S.idAt i with
    | none => simp [Snapshot.covered, hid] at hcov
    | some iid =>
      by_cases heq : iid = id
      · have := h.1 i hi
        simp only [hid, heq, bne_self_eq_false, Bool.false_or] at this
        exact ih1 i this
      · exact ih2 h.2 i hi (by simpa [Snapshot.covered, hid, heq, Item.ident] using hcov)
  -- checkExcluded
  · intro env v k body h i hi
    simp [Snapshot.excludedIdx] at hi
  · intro env v k body id c items i hi ih1 ih2 h j hj
    simp only [checkExcluded, hi, Bool.and_eq_true] at h
    simp only [Snapshot.excludedIdx, List.filterMap_cons, Item.ident, hi, List.mem_cons] at hj
    rcases hj with rfl | hj
    · exact ih1 h.1
    · exact ih2 h.2 j hj
  · intro env v k body id c items hi h
    simp [checkExcluded, hi] at h
  -- checkWitnesses
  · intro env v k body key seen h hnd hseen
    exact ⟨seen, hnd, by simp, hseen⟩
  · intro env v k body key seen id c items hi h
    simp [checkWitnesses, hi] at h
  · intro env v k body key seen id c items i hi x hx ih1 ih3 h hnd hseen
    simp only [checkWitnesses, hi, hx, Bool.and_eq_true, Bool.not_eq_true'] at h
    obtain ⟨⟨hnot, hb⟩, hrest⟩ := h
    have hnot : x ∉ seen := by simpa using hnot
    have hxK : x ∈ M.keysWhere env v body key (M.ofKind k) :=
      (mem_keysWhere _).mpr ⟨i, objectOf_mem hc hi, ih1 hb, cellAt_known hc hx⟩
    obtain ⟨out, hnd', hlen, hsub⟩ := ih3 hrest (List.nodup_cons.mpr ⟨hnot, hnd⟩)
      (by intro y hy; rcases List.mem_cons.mp hy with rfl | hy; exact hxK; exact hseen y hy)
    exact ⟨out, hnd', by simp at hlen ⊢; omega, hsub⟩
  · intro env v k body key seen id c items i hi hn h
    simp only [checkWitnesses, hi] at h
    first
      | (simp at h; done)
      | (split at h
         · exact absurd ‹_› (hn _)
         · simp at h)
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
  -- checkBlocked
  · intro env us targets h b hb hbl
    unfold Snapshot.isBlockedId at hbl
    split at hbl <;> simp at hbl
  · intro env us targets id s c bs ih1 ih2 h b hb hbl
    simp only [checkBlocked, Bool.and_eq_true, List.all_eq_true] at h
    cases hid : S.idAt b with
    | none => simp [Snapshot.isBlockedId, hid] at hbl
    | some bid =>
      by_cases heq : bid = id
      · have := h.1 b hb
        simp only [hid, heq, bne_self_eq_false, Bool.false_or] at this
        split at this
        · rename_i sel hsel
          rw [Bool.and_eq_true] at this
          exact (evalSels_iff env b us).mpr ⟨sel, List.mem_of_getElem? hsel, by
            rw [evalSel_eq, kindIs_keep hc (kindIs_lt this.1), this.1, ih1 b sel this.2]; rfl⟩
        · cases this
      · exact ih2 h.2 b hb (by simpa [Snapshot.isBlockedId, hid, heq, Blocked.ident] using hbl)
  -- checkClears
  · intro env us h b hb
    simp at hb
  · intro env us b bs cl cls ih1 ih2 h x hx s hs hk
    simp only [checkClears, Bool.and_eq_true] at h
    rcases List.mem_cons.mp hx with rfl | hx
    · exact ih1 h.1 s (List.mem_filter.mpr ⟨hs, hk⟩)
    · exact ih2 h.2 x hx s hs hk
  · intro t env us x n1 n2 h
    unfold checkClears at h
    split at h <;> first | (simp at h; done) | (exfalso; solve_by_elim)

end MaeVerify

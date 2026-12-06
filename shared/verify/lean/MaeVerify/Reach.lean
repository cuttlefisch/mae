import MaeVerify.Semantics

/-!
# Reachability in a complete model

`entered` runs `objects.length` rounds of one more edge. These lemmas say that is enough:
an object entered after any number of rounds is entered by then (`entered_stable`).
-/

namespace MaeVerify

variable {M : Model} {rels : List String} {isSrc blocked : Nat → Bool}

local notation "E" => entered M rels isSrc blocked

theorem mem_entered_succ {n b : Nat} : b ∈ E (n + 1) ↔ b < M.objects.length ∧
    ((E n).contains b || enters M rels isSrc blocked (E n) b) = true := by
  simp only [entered, List.mem_filter, List.mem_range]

theorem entered_lt {n b : Nat} (h : b ∈ E n) : b < M.objects.length := by
  cases n with
  | zero => simp [entered] at h
  | succ n => exact (mem_entered_succ.mp h).1

theorem entered_mono {n b : Nat} (h : b ∈ E n) : b ∈ E (n + 1) :=
  mem_entered_succ.mpr ⟨entered_lt h, by simp [h]⟩

theorem entered_mono_le {n m b : Nat} (hnm : n ≤ m) (h : b ∈ E n) : b ∈ E m := by
  induction hnm with
  | refl => exact h
  | step _ ih => exact entered_mono ih

/-- The next round depends on the last only through its members. -/
theorem entered_congr {n m : Nat} (h : ∀ b, b ∈ E n ↔ b ∈ E m) (b : Nat) :
    b ∈ E (n + 1) ↔ b ∈ E (m + 1) := by
  have hc : ∀ x, (E n).contains x = (E m).contains x := by
    intro x
    cases h1 : (E n).contains x <;> cases h2 : (E m).contains x <;> simp_all
  have he : enters M rels isSrc blocked (E n) b = enters M rels isSrc blocked (E m) b := by
    unfold enters; simp only [hc]
  simp only [mem_entered_succ, hc, he]

theorem entered_nodup (n : Nat) : (E n).Nodup := by
  cases n with
  | zero => simp [entered]
  | succ n => exact (List.nodup_range).filter _

theorem entered_length_le (n : Nat) : (E n).length ≤ M.objects.length := by
  cases n with
  | zero => simp [entered]
  | succ n => simpa [entered] using List.length_filter_le _ (List.range M.objects.length)

/-- If every round up to `n` entered something new, `n` objects were entered. -/
theorem entered_grow : ∀ (n : Nat), (∀ k < n, ∃ b ∈ E (k + 1), b ∉ E k) → n ≤ (E n).length
  | 0, _ => Nat.zero_le _
  | n + 1, h => by
    have ih := entered_grow n (fun k hk => h k (by omega))
    obtain ⟨b, hb, hnb⟩ := h n (by omega)
    have hsub : b :: E n ⊆ E (n + 1) := by
      intro x hx
      rcases List.mem_cons.mp hx with rfl | hx
      · exact hb
      · exact entered_mono hx
    have := (List.nodup_cons.mpr ⟨hnb, entered_nodup n⟩).length_le_of_subset hsub
    simp at this
    omega

/-- `objects.length` rounds enter everything any number of rounds does. -/
theorem entered_stable {n b : Nat} (h : b ∈ E n) : b ∈ E M.objects.length := by
  rcases Nat.le_total n M.objects.length with hn | hn
  · exact entered_mono_le hn h
  · by_cases hg : ∀ k < M.objects.length + 1, ∃ b ∈ E (k + 1), b ∉ E k
    · have := entered_grow _ hg
      have := entered_length_le (M := M) (rels := rels) (isSrc := isSrc) (blocked := blocked)
        (M.objects.length + 1)
      omega
    · simp only [Classical.not_forall, not_exists, not_and, Classical.not_not] at hg
      obtain ⟨k, hk, hfix⟩ := hg
      -- From round `k` on, nothing new is entered.
      have hstay : ∀ m, k ≤ m → ∀ x, x ∈ E m → x ∈ E k := by
        intro m hm
        induction hm with
        | refl => exact fun _ hx => hx
        | @step m hkm ih =>
          intro x hx
          have heq : ∀ y, y ∈ E m ↔ y ∈ E k := fun y =>
            ⟨ih y, fun hy => entered_mono_le hkm hy⟩
          exact hfix x ((entered_congr heq x).mp hx)
      exact entered_mono_le (by omega) (hstay n (by omega) b h)

end MaeVerify

//! R7RS §6.7: Strings.
//!
//! ## mae-scheme stance: Immutable strings
//!
//! All strings in mae-scheme are immutable. This is permitted by R7RS §6.7
//! which states: "It is an error to use string-set! on literal strings or
//! on strings returned by symbol->string." We extend this to all strings.
//!
//! **Rationale**: Immutable strings are stored as `Rc<str>` — zero-cost
//! sharing, no `RefCell` overhead, natural interning. Mutable strings would
//! require `Rc<RefCell<String>>` adding 8 bytes per string + runtime borrow
//! checks on every access. Since buffer mutation in MAE happens at the rope
//! level via `(buffer-insert ...)`, not via string-level operations, mutable
//! strings provide no benefit for editor extensions.
//!
//! **Prior art**: Racket, Gauche, Guile, and Kawa all use immutable strings.
//! SRFI-140 standardizes immutable strings. Neovim's Lua has immutable strings.
//! Emacs's own manual notes "very little code would break" if elisp strings
//! became immutable.
//!
//! **Mutation alternatives**: Use `string-append`, `string-copy`, `substring`,
//! and `list->string` to construct new strings. For heavy text manipulation,
//! use buffer operations which work on the rope data structure.
//!
//! **Future**: `(scheme mutable-strings)` library may be added if demanded,
//! using copy-on-write semantics (Gauche's approach).

use std::rc::Rc;

use unicode_normalization::UnicodeNormalization;

use super::char_index::{char_range, index_of};

use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

pub fn register(vm: &mut Vm) {
    vm.register_fn(
        "make-string",
        "Create string of k copies of char",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            let k = args[0].as_int()? as usize;
            let c = if args.len() > 1 {
                args[1].as_char()?
            } else {
                '\0'
            };
            let s: String = std::iter::repeat_n(c, k).collect();
            Ok(Value::String(Rc::from(s.as_str())))
        },
    );

    vm.register_fn(
        "string",
        "Create string from chars",
        Arity::Variadic(0),
        tier::PURE,
        |args| {
            let mut s = String::with_capacity(args.len());
            for a in args {
                s.push(a.as_char()?);
            }
            Ok(Value::String(Rc::from(s.as_str())))
        },
    );

    vm.register_fn(
        "string-length",
        "Length of string",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Int(index_of(rc_str(&args[0])?).chars() as i64)),
    );

    vm.register_fn(
        "string-ref",
        "Character at index",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let s = rc_str(&args[0])?;
            let k = args[1].as_int()? as usize;
            let index = index_of(s);
            index
                .byte(k)
                .filter(|_| k < index.chars())
                .and_then(|b| s[b..].chars().next())
                .map(Value::Char)
                .ok_or_else(|| LispError::user("string-ref: index out of range", vec![]))
        },
    );

    vm.register_fn(
        "substring",
        "Extract substring",
        Arity::Variadic(2),
        tier::PURE,
        |args| {
            // Character indices to byte offsets through the cached index
            // (char_index.rs), so a substring costs its own length, not the string's.
            let part = char_range(&args[0], args, 1, "substring")?;
            Ok(Value::String(Rc::from(part)))
        },
    );

    vm.register_fn(
        "string-append",
        "Concatenate strings",
        Arity::Variadic(0),
        tier::PURE,
        |args| {
            let mut result = String::new();
            for a in args {
                result.push_str(a.as_str()?);
            }
            Ok(Value::String(Rc::from(result.as_str())))
        },
    );

    // Comparison
    vm.register_fn(
        "string=?",
        "String equality",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].as_str()? == args[1].as_str()?)),
    );

    vm.register_fn(
        "string<?",
        "String less than",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].as_str()? < args[1].as_str()?)),
    );

    vm.register_fn(
        "string>?",
        "String greater than",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].as_str()? > args[1].as_str()?)),
    );

    vm.register_fn(
        "string<=?",
        "String less or equal",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].as_str()? <= args[1].as_str()?)),
    );

    vm.register_fn(
        "string>=?",
        "String greater or equal",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].as_str()? >= args[1].as_str()?)),
    );

    // Case-insensitive comparisons (R7RS §6.7)
    vm.register_fn(
        "string-ci=?",
        "Case-insensitive string equality",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let a = fold(args[0].as_str()?);
            let b = fold(args[1].as_str()?);
            Ok(Value::Bool(a == b))
        },
    );

    vm.register_fn(
        "string-ci<?",
        "Case-insensitive string less than",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let a = fold(args[0].as_str()?);
            let b = fold(args[1].as_str()?);
            Ok(Value::Bool(a < b))
        },
    );

    vm.register_fn(
        "string-ci>?",
        "Case-insensitive string greater than",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let a = fold(args[0].as_str()?);
            let b = fold(args[1].as_str()?);
            Ok(Value::Bool(a > b))
        },
    );

    vm.register_fn(
        "string-ci<=?",
        "Case-insensitive string less or equal",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let a = fold(args[0].as_str()?);
            let b = fold(args[1].as_str()?);
            Ok(Value::Bool(a <= b))
        },
    );

    vm.register_fn(
        "string-ci>=?",
        "Case-insensitive string greater or equal",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let a = fold(args[0].as_str()?);
            let b = fold(args[1].as_str()?);
            Ok(Value::Bool(a >= b))
        },
    );

    // Conversion
    vm.register_fn(
        "string->list",
        "Convert string to list of chars",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            let part = char_range(&args[0], args, 1, "string->list")?;
            Ok(Value::list(part.chars().map(Value::Char)))
        },
    );

    vm.register_fn(
        "list->string",
        "Convert list of chars to string",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let v = args[0].to_vec()?;
            let mut s = String::with_capacity(v.len());
            for val in &v {
                s.push(val.as_char()?);
            }
            Ok(Value::String(Rc::from(s.as_str())))
        },
    );

    vm.register_fn(
        "string-copy",
        "Copy a string",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            let part = char_range(&args[0], args, 1, "string-copy")?;
            Ok(Value::String(Rc::from(part)))
        },
    );

    vm.register_fn(
        "string-contains",
        "Does string contain substring?",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let haystack = args[0].as_str()?;
            let needle = args[1].as_str()?;
            Ok(Value::Bool(haystack.contains(needle)))
        },
    );

    vm.register_fn(
        "string-upcase",
        "Uppercase string",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let s = args[0].as_str()?;
            Ok(Value::String(Rc::from(s.to_uppercase().as_str())))
        },
    );

    vm.register_fn(
        "string-downcase",
        "Lowercase string",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let s = args[0].as_str()?;
            Ok(Value::String(Rc::from(s.to_lowercase().as_str())))
        },
    );

    vm.register_fn(
        "string-trim",
        "Trim whitespace from both ends",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let s = args[0].as_str()?;
            Ok(Value::String(Rc::from(s.trim())))
        },
    );

    vm.register_fn(
        "string-split",
        "Split string by delimiter",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let s = args[0].as_str()?;
            let delim = args[1].as_str()?;
            let parts: Vec<Value> = s.split(delim).map(|p| Value::String(Rc::from(p))).collect();
            Ok(Value::list(parts))
        },
    );

    vm.register_fn(
        "string-join",
        "Join list of strings with separator",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            // Strings and symbols (by name); anything else is an error, never
            // silently left out (the runtime's shadowing copy dropped them).
            let v = args[0].to_vec()?;
            let sep = args[1].as_str()?;
            let parts = v
                .iter()
                .map(|x| match x {
                    Value::String(s) => Ok(s.to_string()),
                    Value::Symbol(s) => Ok(s.name().to_string()),
                    other => Err(LispError::type_error(
                        "string-join: a string or symbol",
                        other.type_name(),
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::String(Rc::from(parts.join(sep).as_str())))
        },
    );

    // mae-scheme: strings are immutable. See module-level doc for rationale.
    // These functions are registered to provide clear error messages rather
    // than "undefined variable" errors when users try to call them.

    vm.register_fn(
        "string-set!",
        "Mutate character in string. Error: mae-scheme strings are immutable. Use string-copy + string-append to build new strings.",
        Arity::Fixed(3), tier::PURE,
        |_args| Err(LispError::user(
            "string-set!: mae-scheme strings are immutable. Use (string-append (substring s 0 k) (string c) (substring s (+ k 1))) to create a modified copy.",
            vec![],
        )),
    );

    vm.register_fn(
        "string-copy!",
        "Copy into string. Error: mae-scheme strings are immutable. Use substring + string-append instead.",
        Arity::Variadic(3), tier::PURE,
        |_args| Err(LispError::user(
            "string-copy!: mae-scheme strings are immutable. Use substring and string-append to construct new strings.",
            vec![],
        )),
    );

    vm.register_fn(
        "string-fill!",
        "Fill string with character. Error: mae-scheme strings are immutable. Use make-string instead.",
        Arity::Variadic(2), tier::PURE,
        |_args| Err(LispError::user(
            "string-fill!: mae-scheme strings are immutable. Use (make-string k char) to create a new string filled with a character.",
            vec![],
        )),
    );

    vm.register_fn(
        "string-foldcase",
        "Full Unicode case folding (ß folds to ss, final sigma to sigma)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::String(Rc::from(fold(args[0].as_str()?).as_ref()))),
    );

    register_unicode(vm);
}

/// Unicode normalization, kept out of `register`'s already long body.
fn register_unicode(vm: &mut Vm) {
    vm.register_fn(
        "string-normalize-nfc",
        "The string in Unicode Normalization Form C (composed)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::string(args[0].as_str()?.nfc().collect::<String>())),
    );

    vm.register_fn(
        "string-normalize-nfd",
        "The string in Unicode Normalization Form D (decomposed)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::string(args[0].as_str()?.nfd().collect::<String>())),
    );

    // The compatibility forms also replace a character by its plain
    // equivalent ("²" by "2", "ﬁ" by "fi"), losing the distinction, which is
    // what makes text from different sources compare and match alike.
    vm.register_fn(
        "string-normalize-nfkc",
        "The string in Unicode Normalization Form KC (compatibility, composed)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::string(args[0].as_str()?.nfkc().collect::<String>())),
    );

    vm.register_fn(
        "string-normalize-nfkd",
        "The string in Unicode Normalization Form KD (compatibility, decomposed)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::string(args[0].as_str()?.nfkd().collect::<String>())),
    );
}

/// The string's shared allocation, which the character index is keyed by.
fn rc_str(v: &Value) -> Result<&Rc<str>, LispError> {
    match v {
        Value::String(s) => Ok(s),
        other => Err(LispError::type_error("string", other.type_name())),
    }
}

/// Full Unicode case folding (CaseFolding.txt, statuses C and F), as R7RS
/// asks of string-foldcase and the string-ci procedures: "Straße" and
/// "STRASSE" fold alike, which lowercasing does not do. Deliberately not
/// `mae_names::fold_key`: R7RS folds without normalizing, and this is string
/// comparison for Scheme code, not a stored name's identity.
pub(crate) fn fold(s: &str) -> std::borrow::Cow<'_, str> {
    icu_casemap::CaseMapper::new().fold_string(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(code: &str) -> Value {
        let mut vm = Vm::new();
        crate::stdlib::register_stdlib(&mut vm);
        vm.eval(code).unwrap()
    }

    #[test]
    fn test_make_string() {
        assert_eq!(eval("(make-string 3 #\\a)"), Value::String(Rc::from("aaa")));
    }

    #[test]
    fn test_string_ops() {
        assert_eq!(eval("(string-length \"hello\")"), Value::Int(5));
        assert_eq!(eval("(string-ref \"hello\" 1)"), Value::Char('e'));
        assert_eq!(
            eval("(substring \"hello\" 1 3)"),
            Value::String(Rc::from("el"))
        );
    }

    #[test]
    fn test_string_append() {
        assert_eq!(
            eval("(string-append \"hello\" \" \" \"world\")"),
            Value::String(Rc::from("hello world"))
        );
    }

    #[test]
    fn test_string_comparison() {
        assert_eq!(eval("(string=? \"abc\" \"abc\")"), Value::Bool(true));
        assert_eq!(eval("(string<? \"abc\" \"abd\")"), Value::Bool(true));
    }

    #[test]
    fn test_string_list_conversion() {
        assert_eq!(eval("(car (string->list \"abc\"))"), Value::Char('a'));
        assert_eq!(
            eval("(list->string '(#\\a #\\b #\\c))"),
            Value::String(Rc::from("abc"))
        );
    }

    #[test]
    fn test_string_case() {
        assert_eq!(
            eval("(string-upcase \"hello\")"),
            Value::String(Rc::from("HELLO"))
        );
        assert_eq!(
            eval("(string-downcase \"HELLO\")"),
            Value::String(Rc::from("hello"))
        );
    }

    #[test]
    fn test_string_contains() {
        assert_eq!(
            eval("(string-contains \"hello world\" \"world\")"),
            Value::Bool(true)
        );
    }

    #[test]
    fn test_string_split_join() {
        assert_eq!(
            eval("(car (string-split \"a,b,c\" \",\"))"),
            Value::String(Rc::from("a"))
        );
        assert_eq!(
            eval("(string-join '(\"a\" \"b\" \"c\") \",\")"),
            Value::String(Rc::from("a,b,c"))
        );
    }
}

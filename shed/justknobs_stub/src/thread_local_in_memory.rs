/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use std::cell::RefCell;
/// JustKnobs implementation that thread-local memory for storage. Meant to be used in unit tests.
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::Arc;
use std::thread_local;

use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use futures::Future;
use futures::FutureExt;
use futures::future::poll_fn;
use just_knobs_struct::JustKnobs as JustKnobsStruct;

use crate::JustKnobs;

thread_local! {
    static JUST_KNOBS: RefCell<Option<Arc<JustKnobsInMemory>>> = Default::default()
}
pub fn in_use() -> bool {
    JUST_KNOBS.with(|jk| jk.borrow().is_some())
}

#[derive(Clone, Default)]
pub struct JustKnobsInMemory {
    defaults: HashMap<String, KnobVal>,
    switches: HashMap<String, HashMap<String, KnobVal>>,
}
impl JustKnobsInMemory {
    pub fn new(val: HashMap<String, KnobVal>) -> Self {
        Self {
            defaults: val,
            switches: HashMap::new(),
        }
    }

    /// Override one switch value on a knob. A matching switch value takes
    /// precedence over the knob default; an unlisted or missing switch falls
    /// back to the default.
    #[must_use]
    pub fn with_switch(
        mut self,
        name: impl Into<String>,
        switch_val: impl Into<String>,
        val: KnobVal,
    ) -> Self {
        self.switches
            .entry(name.into())
            .or_default()
            .insert(switch_val.into(), val);
        self
    }

    pub fn from_json(just_knobs_json: &str) -> Result<Self> {
        let just_knobs_struct: JustKnobsStruct = serde_json::from_str(just_knobs_json)?;
        Ok(Self::from(&just_knobs_struct))
    }

    fn lookup(&self, name: &str, switch_val: Option<&str>) -> Option<KnobVal> {
        switch_val
            .and_then(|s| self.switches.get(name)?.get(s))
            .or_else(|| self.defaults.get(name))
            .copied()
    }
}

impl From<&JustKnobsStruct> for JustKnobsInMemory {
    fn from(jk: &JustKnobsStruct) -> Self {
        Self {
            defaults: jk
                .bools
                .iter()
                .map(|(k, v)| (k.clone(), KnobVal::Bool(*v)))
                .chain(jk.ints.iter().map(|(k, v)| (k.clone(), KnobVal::Int(*v))))
                .collect(),
            switches: HashMap::new(),
        }
    }
}

#[derive(Copy, Clone)]
pub enum KnobVal {
    Bool(bool),
    Int(i64),
}

pub(crate) struct ThreadLocalInMemoryJustKnobsImpl;
impl JustKnobs for ThreadLocalInMemoryJustKnobsImpl {
    fn eval(name: &str, _hash_val: Option<&str>, switch_val: Option<&str>) -> Result<bool> {
        let value = JUST_KNOBS.with(|jk| match jk.borrow().deref() {
            Some(jk) => jk
                .lookup(name, switch_val)
                .ok_or_else(|| anyhow!("Missing just knobs bool: {}", name)),
            None => bail!("Thread local JUST_KNOBS is not set"),
        })?;

        match value {
            KnobVal::Int(_v) => Err(anyhow!(
                "JustKnobs knob {} has type int while expected bool",
                name,
            )),
            KnobVal::Bool(b) => Ok(b),
        }
    }

    fn get(name: &str, switch_val: Option<&str>) -> Result<i64> {
        let value = JUST_KNOBS.with(|jk| match jk.borrow().deref() {
            Some(jk) => jk
                .lookup(name, switch_val)
                .ok_or_else(|| anyhow!("Missing just knobs int: {}", name)),
            None => bail!("Thread local JUST_KNOBS is not set"),
        })?;

        match value {
            KnobVal::Bool(_b) => Err(anyhow!(
                "JustKnobs knob {} has type bool while expected int",
                name,
            )),
            KnobVal::Int(v) => Ok(v),
        }
    }
}

struct ResetGuard(Option<Arc<JustKnobsInMemory>>);

impl Drop for ResetGuard {
    fn drop(&mut self) {
        let old = self.0.take();
        let _ = JUST_KNOBS.try_with(|jk| {
            if let Ok(mut guard) = jk.try_borrow_mut() {
                *guard = old;
            }
        });
    }
}

/// A helper function to override jk during a closure's execution. Useful for unit tests.
/// JK values that not present in `new_just_knobs` are are not modified.
/// Overriding a knob's default clears prior switches on that knob, while switch-only
/// overrides merge into existing switches.
pub fn with_just_knobs<T>(new_just_knobs: JustKnobsInMemory, f: impl FnOnce() -> T) -> T {
    let old_just_knobs = JUST_KNOBS.with(|jk| jk.borrow().clone());
    let merged_just_knobs = Arc::new(merge_just_knobs(old_just_knobs, new_just_knobs));

    let _guard = ResetGuard(JUST_KNOBS.with(|jk| jk.replace(Some(merged_just_knobs))));
    f()
}

/// A helper function to override jk during an async closure's execution. Useful for unit tests.
/// JK values that not present in `new_just_knobs` are are not modified.
/// Overriding a knob's default clears prior switches on that knob, while switch-only
/// overrides merge into existing switches. Inherited overrides are captured at wrapper
/// creation and installed only during polling.
pub fn with_just_knobs_async<Out, Fut: Future<Output = Out> + Unpin>(
    new_just_knobs: JustKnobsInMemory,
    mut fut: Fut,
) -> impl Future<Output = Out> {
    let old_just_knobs = JUST_KNOBS.with(|jk| jk.borrow().clone());
    let merged_just_knobs = Arc::new(merge_just_knobs(old_just_knobs, new_just_knobs));

    poll_fn(move |cx| {
        let _guard = ResetGuard(JUST_KNOBS.with(|jk| jk.replace(Some(merged_just_knobs.clone()))));
        fut.poll_unpin(cx)
    })
}

/// A helper function to override jk. Useful for unit tests where we need an override
/// that isn't tied to a single closure/future.
/// JK values that not present in `new_just_knobs` are not modified.
/// Overriding a knob's default clears prior switches on that knob, while switch-only
/// overrides merge into existing switches.
pub fn override_just_knobs(new_just_knobs: JustKnobsInMemory) {
    JUST_KNOBS.with(|t| {
        let mut t = t.borrow_mut();
        *t = Some(Arc::new(merge_just_knobs(t.take(), new_just_knobs)));
    });
}

/// A helper function to merge in new jk values. Old jk values that are not present
/// in `new_just_knobs` are preserved, while values that are present are overridden.
/// Overriding a knob's default clears prior switches on that knob, while switch-only
/// overrides merge into existing switches.
fn merge_just_knobs(
    old_just_knobs: Option<Arc<JustKnobsInMemory>>,
    new_just_knobs: JustKnobsInMemory,
) -> JustKnobsInMemory {
    let old_just_knobs = match old_just_knobs {
        Some(old_just_knobs) => old_just_knobs,
        None => return new_just_knobs,
    };

    let mut merged_just_knobs = JustKnobsInMemory::clone(&old_just_knobs);
    for (jk_key, jk_value) in new_just_knobs.defaults {
        merged_just_knobs.switches.remove(&jk_key);
        merged_just_knobs.defaults.insert(jk_key, jk_value);
    }
    for (jk_key, jk_switches) in new_just_knobs.switches {
        merged_just_knobs
            .switches
            .entry(jk_key)
            .or_default()
            .extend(jk_switches);
    }

    merged_just_knobs
}

#[cfg(test)]
mod test {
    use std::panic::AssertUnwindSafe;
    use std::panic::catch_unwind;
    use std::task::Context;
    use std::task::Poll;

    use futures::task::noop_waker;
    use maplit::hashmap;

    use super::*;

    #[test]
    fn test_with_just_knobs() {
        assert!(ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).is_err());

        override_just_knobs(JustKnobsInMemory::new(hashmap! {
            "my/config:knob1".to_string() => KnobVal::Bool(false),
            "my/config:knob3".to_string() => KnobVal::Int(3),
        }));

        assert!(!ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap());
        assert_eq!(
            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
            3,
        );

        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:knob1".to_string() => KnobVal::Bool(true),
                "my/config:knob2".to_string() => KnobVal::Int(2),
            }),
            || {
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap(),
                );
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/non_existing_config:knob1",
                        None,
                        None
                    )
                    .is_err(),
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                    2
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
                    3
                );
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/non_existing_config:knob2", None)
                        .is_err(),
                );
            },
        );
    }

    #[tokio::test]
    async fn test_with_just_knobs_async() {
        assert!(ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).is_err());

        override_just_knobs(JustKnobsInMemory::new(hashmap! {
            "my/config:knob1".to_string() => KnobVal::Bool(false),
            "my/config:knob3".to_string() => KnobVal::Int(3),
        }));

        assert!(!ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap());
        assert_eq!(
            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
            3,
        );

        with_just_knobs_async(
            JustKnobsInMemory::new(hashmap! {
                "my/config:knob1".to_string() => KnobVal::Bool(true),
                "my/config:knob2".to_string() => KnobVal::Int(2),
            }),
            async {
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap(),
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                    2
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
                    3
                );
            }
            .boxed(),
        )
        .await;
    }

    #[test]
    fn test_nested_with_just_knobs() {
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:knob1".to_string() => KnobVal::Bool(false),
                "my/config:knob2".to_string() => KnobVal::Int(5),
            }),
            || {
                with_just_knobs(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:knob1".to_string() => KnobVal::Bool(true),
                        "my/config:knob2".to_string() => KnobVal::Int(4),
                    }),
                    || {
                        assert!(
                            ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None)
                                .unwrap(),
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                            4
                        );
                    },
                );

                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap(),
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                    5,
                );
            },
        );
    }

    #[tokio::test]
    async fn test_nested_with_just_knobs_async() {
        with_just_knobs_async(
            JustKnobsInMemory::new(hashmap! {
                "my/config:knob1".to_string() => KnobVal::Bool(false),
                "my/config:knob2".to_string() => KnobVal::Int(5),
            }),
            async {
                with_just_knobs_async(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:knob1".to_string() => KnobVal::Bool(true),
                        "my/config:knob2".to_string() => KnobVal::Int(4),
                    }),
                    async {
                        assert!(
                            ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None)
                                .unwrap(),
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                            4
                        );
                    }
                    .boxed(),
                )
                .await;

                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob1", None, None).unwrap(),
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob2", None).unwrap(),
                    5,
                );
            }
            .boxed(),
        )
        .await;
    }

    #[test]
    fn test_override_just_knobs() {
        override_just_knobs(JustKnobsInMemory::new(hashmap! {
            "my/config:knob3".to_string() => KnobVal::Int(7),
            "my/config:knob4".to_string() => KnobVal::Bool(true),
        }));

        assert_eq!(
            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
            7
        );
        assert!(ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob4", None, None).unwrap());

        override_just_knobs(JustKnobsInMemory::new(hashmap! {
            "my/config:knob4".to_string() => KnobVal::Bool(false),
            "my/config:knob5".to_string() => KnobVal::Int(13),
        }));

        assert_eq!(
            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob3", None).unwrap(),
            7
        );
        assert!(!ThreadLocalInMemoryJustKnobsImpl::eval("my/config:knob4", None, None).unwrap());
        assert_eq!(
            ThreadLocalInMemoryJustKnobsImpl::get("my/config:knob5", None).unwrap(),
            13
        );
    }

    #[test]
    fn test_bool_switch() {
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:sw_knob".to_string() => KnobVal::Bool(false),
            })
            .with_switch("my/config:sw_knob", "on", KnobVal::Bool(true)),
            || {
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval("my/config:sw_knob", None, Some("on"))
                        .unwrap()
                );
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/config:sw_knob",
                        None,
                        Some("other")
                    )
                    .unwrap()
                );
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:sw_knob", None, None)
                        .unwrap()
                );
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:sw_knob", None, Some(""))
                        .unwrap()
                );
                assert!(crate::eval("my/config:sw_knob", None, Some("on")).unwrap());
                assert!(!crate::eval("my/config:sw_knob", None, Some("other")).unwrap());
            },
        );

        with_just_knobs(
            JustKnobsInMemory::default().with_switch(
                "my/config:switch_only",
                "on",
                KnobVal::Bool(true),
            ),
            || {
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/config:switch_only",
                        None,
                        Some("on")
                    )
                    .unwrap()
                );
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/config:switch_only",
                        None,
                        Some("other")
                    )
                    .is_err()
                );
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval("my/config:switch_only", None, None)
                        .is_err()
                );
                assert!(crate::eval("my/config:switch_only", None, Some("on")).unwrap());
            },
        );
    }

    #[test]
    fn test_int_switch() {
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:int_knob".to_string() => KnobVal::Int(3),
            })
            .with_switch("my/config:int_knob", "big", KnobVal::Int(42)),
            || {
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:int_knob", Some("big"))
                        .unwrap(),
                    42
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:int_knob", Some("other"))
                        .unwrap(),
                    3
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:int_knob", None).unwrap(),
                    3
                );
                assert_eq!(crate::get("my/config:int_knob", Some("big")).unwrap(), 42);
                assert_eq!(
                    crate::get_as::<u64>("my/config:int_knob", Some("big")).unwrap(),
                    42u64
                );
                assert_eq!(
                    crate::get_as::<u64>("my/config:int_knob", Some("other")).unwrap(),
                    3u64
                );
            },
        );
    }

    #[test]
    fn test_switch_type_mismatch() {
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:mismatch".to_string() => KnobVal::Bool(false),
            })
            .with_switch("my/config:mismatch", "bad", KnobVal::Int(1)),
            || {
                assert!(
                    ThreadLocalInMemoryJustKnobsImpl::eval("my/config:mismatch", None, Some("bad"))
                        .is_err()
                );
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/config:mismatch",
                        None,
                        Some("other")
                    )
                    .unwrap()
                );
            },
        );
    }

    #[test]
    fn test_nested_switch_merge() {
        // Outer switch + inner default: inner default wins and clears outer switch.
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:k".to_string() => KnobVal::Int(1),
            })
            .with_switch("my/config:k", "s1", KnobVal::Int(7)),
            || {
                with_just_knobs(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:k".to_string() => KnobVal::Int(9),
                    }),
                    || {
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k", None).unwrap(),
                            9
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k", Some("s1"))
                                .unwrap(),
                            9
                        );
                    },
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k", None).unwrap(),
                    1
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k", Some("s1")).unwrap(),
                    7
                );
            },
        );

        // Outer switch + inner switch-only: inner s1 wins, outer default and other
        // switches stay intact, and outer s1 is restored afterward.
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:k2".to_string() => KnobVal::Int(1),
            })
            .with_switch("my/config:k2", "s1", KnobVal::Int(7))
            .with_switch("my/config:k2", "s2", KnobVal::Int(8)),
            || {
                with_just_knobs(
                    JustKnobsInMemory::default()
                        .with_switch("my/config:k2", "s1", KnobVal::Int(70))
                        .with_switch("my/config:k2", "s3", KnobVal::Int(30)),
                    || {
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s1"))
                                .unwrap(),
                            70
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s2"))
                                .unwrap(),
                            8
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s3"))
                                .unwrap(),
                            30
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", None).unwrap(),
                            1
                        );
                    },
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s1")).unwrap(),
                    7
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s2")).unwrap(),
                    8
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", Some("s3")).unwrap(),
                    1
                );
                assert_eq!(
                    ThreadLocalInMemoryJustKnobsImpl::get("my/config:k2", None).unwrap(),
                    1
                );
            },
        );

        // Outer switch + inner default + inner switch: inner wins, outer switch cleared.
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:k3".to_string() => KnobVal::Int(1),
            })
            .with_switch("my/config:k3", "s1", KnobVal::Int(7)),
            || {
                with_just_knobs(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:k3".to_string() => KnobVal::Int(9),
                    })
                    .with_switch("my/config:k3", "s2", KnobVal::Int(11)),
                    || {
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k3", None).unwrap(),
                            9
                        );
                        // s1 was cleared when the default was overridden.
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k3", Some("s1"))
                                .unwrap(),
                            9
                        );
                        assert_eq!(
                            ThreadLocalInMemoryJustKnobsImpl::get("my/config:k3", Some("s2"))
                                .unwrap(),
                            11
                        );
                    },
                );
            },
        );
    }

    #[test]
    fn test_with_just_knobs_panic_safety() {
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:panic_knob".to_string() => KnobVal::Bool(false),
            }),
            || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    with_just_knobs(
                        JustKnobsInMemory::new(hashmap! {
                            "my/config:panic_knob".to_string() => KnobVal::Bool(true),
                        }),
                        || {
                            assert!(
                                ThreadLocalInMemoryJustKnobsImpl::eval(
                                    "my/config:panic_knob",
                                    None,
                                    None
                                )
                                .unwrap(),
                                "inner override should be active before panic"
                            );
                            panic!("boom sync");
                        },
                    )
                }));
                let err = res.unwrap_err();
                assert_eq!(err.downcast_ref::<&str>(), Some(&"boom sync"));
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:panic_knob", None, None)
                        .unwrap(),
                    "TLS not restored after panic in with_just_knobs"
                );
                assert!(!crate::eval("my/config:panic_knob", None, None).unwrap());
            },
        );
    }

    #[test]
    fn test_with_just_knobs_panic_safety_no_outer() {
        assert!(ThreadLocalInMemoryJustKnobsImpl::eval("my/config:no_outer", None, None).is_err());
        let res = catch_unwind(AssertUnwindSafe(|| {
            with_just_knobs(
                JustKnobsInMemory::new(hashmap! {
                    "my/config:no_outer".to_string() => KnobVal::Bool(true),
                }),
                || {
                    assert!(
                        ThreadLocalInMemoryJustKnobsImpl::eval("my/config:no_outer", None, None)
                            .unwrap(),
                        "inner override should be active before panic"
                    );
                    panic!("boom no outer");
                },
            )
        }));
        let err = res.unwrap_err();
        assert_eq!(err.downcast_ref::<&str>(), Some(&"boom no outer"));
        assert!(ThreadLocalInMemoryJustKnobsImpl::eval("my/config:no_outer", None, None).is_err());
        assert!(!in_use());
    }

    #[tokio::test]
    async fn test_with_just_knobs_async_panic_safety() {
        with_just_knobs_async(
            JustKnobsInMemory::new(hashmap! {
                "my/config:panic_knob_async".to_string() => KnobVal::Bool(false),
            }),
            async {
                let fut = with_just_knobs_async(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:panic_knob_async".to_string() => KnobVal::Bool(true),
                    }),
                    async {
                        assert!(
                            ThreadLocalInMemoryJustKnobsImpl::eval(
                                "my/config:panic_knob_async",
                                None,
                                None
                            )
                            .unwrap(),
                            "inner override should be active before panic"
                        );
                        panic!("boom async");
                    }
                    .boxed(),
                );
                let res = AssertUnwindSafe(fut).catch_unwind().await;
                let err = res.unwrap_err();
                assert_eq!(err.downcast_ref::<&str>(), Some(&"boom async"));
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval(
                        "my/config:panic_knob_async",
                        None,
                        None
                    )
                    .unwrap(),
                    "TLS not restored after panic in with_just_knobs_async"
                );
                assert!(!crate::eval("my/config:panic_knob_async", None, None).unwrap());
            }
            .boxed(),
        )
        .await;
        assert!(!in_use());
    }

    #[test]
    fn test_with_just_knobs_async_restores_across_pending() {
        use std::cell::Cell;

        let first_poll = Cell::new(true);
        with_just_knobs(
            JustKnobsInMemory::new(hashmap! {
                "my/config:pending_knob".to_string() => KnobVal::Bool(false),
            }),
            || {
                let waker = noop_waker();
                let mut cx = Context::from_waker(&waker);
                let mut fut = Box::pin(with_just_knobs_async(
                    JustKnobsInMemory::new(hashmap! {
                        "my/config:pending_knob".to_string() => KnobVal::Bool(true),
                    }),
                    poll_fn(|_| {
                        if first_poll.take() {
                            assert!(
                                ThreadLocalInMemoryJustKnobsImpl::eval(
                                    "my/config:pending_knob",
                                    None,
                                    None
                                )
                                .unwrap(),
                                "inner override should be active on first poll"
                            );
                            Poll::<()>::Pending
                        } else {
                            assert!(
                                ThreadLocalInMemoryJustKnobsImpl::eval(
                                    "my/config:pending_knob",
                                    None,
                                    None
                                )
                                .unwrap(),
                                "inner override should be active on second poll"
                            );
                            Poll::Ready(())
                        }
                    }),
                ));
                assert!(fut.as_mut().poll(&mut cx).is_pending());
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:pending_knob", None, None)
                        .unwrap(),
                    "outer override should be visible between polls"
                );
                assert!(fut.as_mut().poll(&mut cx).is_ready());
                assert!(
                    !ThreadLocalInMemoryJustKnobsImpl::eval("my/config:pending_knob", None, None)
                        .unwrap()
                );
                assert!(!crate::eval("my/config:pending_knob", None, None).unwrap());
            },
        );
        assert!(!in_use());
    }
}

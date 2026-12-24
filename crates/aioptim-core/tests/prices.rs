//! The price table: bundled, downloaded and overridden.

mod common;

use aioptim_core::Prices;
use common::Machine;

const API: &str = r#"{
  "anthropic": {"id": "anthropic", "models": {
    "claude-new": {"cost": {"input": 4, "output": 20, "cache_read": 0.4, "cache_write": 5}},
    "claude-free": {"cost": {"input": 0, "output": 0}},
    "claude-unpriced": {}
  }},
  "reseller": {"models": {"claude-new": {"cost": {"input": 9, "output": 9}}}}
}"#;

#[test]
fn a_model_is_found_however_the_harness_spells_it() {
    let p = Prices::bundled();
    let opus = p.get("claude-opus-5-6").unwrap();
    for name in [
        "anthropic/claude-opus-5-6",
        "claude-opus-5-6[1m]",
        "claude-opus-5-6-20261201",
    ] {
        assert_eq!(p.get(name), Some(opus), "{name}");
    }
    assert_eq!(p.get("claude-opus-5-6-turbo"), None);
    assert_eq!(p.get(""), None);
}

#[test]
fn models_dev_is_read_and_kept_only_when_newer() {
    let m = Machine::new();
    let new = Prices::from_models_dev(API, "2099-01-01").unwrap();
    assert_eq!(new.models.len(), 1);
    let price = new.get("claude-new").unwrap();
    assert_eq!((price.input, price.cache_write_1h), (4.0, Some(8.0)));
    new.save(&m.env()).unwrap();
    assert_eq!(Prices::read(&m.env()), new);

    // A release with a newer table wins over an old download.
    Prices::from_models_dev(API, "2020-01-01")
        .unwrap()
        .save(&m.env())
        .unwrap();
    assert_eq!(Prices::read(&m.env()), Prices::bundled());
}

#[test]
fn anything_else_is_refused() {
    for bad in ["<html>", "{}", "[]"] {
        assert!(Prices::from_models_dev(bad, "2099-01-01").is_err(), "{bad}");
    }
}

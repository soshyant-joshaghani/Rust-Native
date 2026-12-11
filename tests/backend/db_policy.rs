//! The decision a start makes when a migration file no longer matches what ran on the database.
//! The wipe and rebuild themselves need a real Postgres; the rule that triggers them does not.

use rust_native::core::db::{decide_drift, DriftDecision};

fn changed() -> Vec<String> {
    vec!["0001_initial.sql".to_string()]
}

#[test]
fn no_drift_never_wipes_whatever_the_variable_says() {
    for local in [true, false] {
        for target in [None, Some("app"), Some("other")] {
            assert_eq!(
                decide_drift(&[], local, "app", target),
                DriftDecision::Proceed,
                "local={local} target={target:?}"
            );
        }
    }
}

#[test]
fn drift_outside_local_refuses_to_start() {
    match decide_drift(&changed(), false, "app", None) {
        DriftDecision::Refuse(message) => {
            assert!(message.contains("0001_initial.sql"), "{message}");
            assert!(message.contains("new migration"), "{message}");
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn drift_in_local_only_warns() {
    assert_eq!(
        decide_drift(&changed(), true, "app", None),
        DriftDecision::Warn
    );
}

#[test]
fn the_variable_naming_this_database_resets_it_anywhere() {
    for local in [true, false] {
        assert_eq!(
            decide_drift(&changed(), local, "app", Some("app")),
            DriftDecision::Reset
        );
    }
    // Surrounding whitespace from a .env file does not matter.
    assert_eq!(
        decide_drift(&changed(), false, "app", Some(" app ")),
        DriftDecision::Reset
    );
}

#[test]
fn the_variable_naming_another_database_refuses_instead_of_being_ignored() {
    for local in [true, false] {
        match decide_drift(&changed(), local, "app", Some("staging_db")) {
            DriftDecision::Refuse(message) => {
                assert!(
                    message.contains("staging_db") && message.contains("`app`"),
                    "{message}"
                );
            }
            other => panic!("local={local}: got {other:?}"),
        }
    }
}

#[test]
fn an_empty_variable_counts_as_unset() {
    assert!(matches!(
        decide_drift(&changed(), false, "app", Some("  ")),
        DriftDecision::Refuse(_)
    ));
    assert_eq!(
        decide_drift(&changed(), true, "app", Some("")),
        DriftDecision::Warn
    );
}

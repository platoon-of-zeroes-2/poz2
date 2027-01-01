//! The match around the fighting: rules, orders, votes, statistics and events.

pub mod ai_takeover;
pub mod allied_logistics;
#[cfg(test)]
pub(crate) mod command_card_and_camera_tests;
pub mod field_discipline;
pub mod map_audit;
#[cfg(test)]
pub(crate) mod map_audit_regression_tests;
pub mod map_entry_points;
#[cfg(test)]
pub(crate) mod map_torture_tests;
pub mod match_analytics;
#[cfg(test)]
pub(crate) mod match_analytics_tests;
pub mod match_metrics;
pub mod match_rules;
#[cfg(test)]
pub(crate) mod match_rules_and_snapshot_tests;
pub mod order_rules;
pub mod queued_orders;
pub mod retail_camera;
#[cfg(test)]
pub(crate) mod soak_regression_tests;
pub mod surrender_vote;
pub mod tactical_pings;
pub mod team_calls;
#[cfg(test)]
mod team_calls_tests;
#[cfg(test)]
pub(crate) mod team_sides_tests;
pub mod voice_triggers;

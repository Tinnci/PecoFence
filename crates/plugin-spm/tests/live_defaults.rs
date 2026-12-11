use pecofence_plugin_api::{PanelConfig, PanelProvider};
use pecofence_plugin_spm::{board, issues};
fn config<T: serde::Serialize>(value: T) -> PanelConfig {
    PanelConfig {
        version: 1,
        bytes: serde_json::to_vec(&value).unwrap().into(),
    }
}
#[test]
fn release_providers_accept_projectless_live_configs() {
    for (provider, value) in [
        (
            &board::BoardPlugin as &dyn PanelProvider,
            board::live_config().1,
        ),
        (
            &issues::IssuesPlugin as &dyn PanelProvider,
            issues::live_config().1,
        ),
    ] {
        provider.validate(&config(value)).unwrap();
    }
    assert!(
        issues::IssuesPlugin
            .validate(&config(issues::Config {
                demo: false,
                project_id: String::new(),
                navigation_origins: Default::default(),
            }))
            .is_err()
    );
}
#[cfg(not(feature = "demo-data"))]
#[test]
fn normal_builds_require_developer_opt_in_for_demo_data() {
    use pecofence_plugin_spm::{ci_watch, planning};
    for (provider, cfg) in [
        (
            &board::BoardPlugin as &dyn PanelProvider,
            config(board::demo_config().1),
        ),
        (
            &issues::IssuesPlugin as &dyn PanelProvider,
            config(issues::demo_config().1),
        ),
        (
            &ci_watch::CiWatchPlugin as &dyn PanelProvider,
            config(ci_watch::demo_config().1),
        ),
        (
            &planning::PlanningPlugin as &dyn PanelProvider,
            config(planning::demo_config().1),
        ),
    ] {
        assert!(provider.validate(&cfg).is_err());
    }
}

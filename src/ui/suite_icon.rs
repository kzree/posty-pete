use domain::test_suite::SuiteType;
use gpui_component::Icon;
use gpui_kit_assets::IconName as LucideIcon;

/// The icon for an API test suite or a load test.
pub fn suite_icon(suite_type: SuiteType) -> Icon {
    match suite_type {
        SuiteType::Api => Icon::new(LucideIcon::ListChecks),
        SuiteType::Load => Icon::new(LucideIcon::Gauge),
    }
}

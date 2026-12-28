//! The settings of the program a module declares

// surface: What a setting is about
pub use engine::settings::about;
// surface: The bounds `min..=max` of a number setting
pub use engine::settings::bounds;
// surface: The «Налаштування програми розділу» menu item for the settings of `module` in its
// section `section`
pub use engine::settings::screen;
// surface: A value per organization that overrides the database value (`Setting::get_for`)
pub use engine::settings::PerOrg;
// surface: A program setting with the type of its value: its declaration (`SettingDef`) and the way
// to read it
pub use engine::settings::Setting;
// surface: The declaration of a program setting
pub use engine::settings::SettingDef;

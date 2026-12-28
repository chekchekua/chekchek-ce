//! The harness for the tests of a module over the books: the module on the real engine, with the
//! same bridge, checks and rights as in the program. A test host answers what its author expects a
//! call to return, so it cannot show that the core refuses the call; this harness does.
//!
//! Only tests turn on the feature `test-stubs` (in their `[dev-dependencies]`).

pub use engine::testing::{TestApp, TestAppBuilder};
use engine::{Manifest, Module, ModuleBuilder};
use module_sdk::ExtensionModule;

/// The bridged module by value, as the builder takes it.
struct Assembled(&'static dyn Module);

impl Module for Assembled {
    fn manifest(&self) -> Manifest {
        self.0.manifest()
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        self.0.register(m);
    }

    fn type_path(&self) -> &'static str {
        self.0.type_path()
    }
}

/// The engine with the modules `modules`, not built yet: a test of the refusals of the build calls
/// [`TestAppBuilder::build_error`].
pub fn builder(modules: &[&'static dyn ExtensionModule]) -> TestAppBuilder {
    modules.iter().fold(TestApp::builder(), |b, m| {
        b.module(Assembled(crate::bridge(*m)))
    })
}

/// The application of the engine with one module, on a new database.
pub fn app(module: &'static dyn ExtensionModule) -> TestApp {
    builder(&[module]).build()
}

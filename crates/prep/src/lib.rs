//! Data Preparation: step-based recipes over local data files.
//!
//! * [`recipe`]: the recipe document (sources and steps), stored as JSON.
//! * [`compile`]: a recipe becomes one DuckDB query, one CTE per step.
//! * [`exec`]: columns after every step, bounded previews, row counts and
//!   full runs to a file, all running that same query.
//! * [`store`]: recipe files in a project (`recipes/<id>.hdr.json`).
//!
//! Python and Spark transformations are planned for later phases; recipes
//! only compile to SQL today.

pub mod compile;
pub mod exec;
pub mod recipe;
pub mod store;

pub use compile::{CompileError, Plan, check_fragment, compile, compile_source};
pub use exec::{
    At, ColumnInfo, PrepError, StagedSource, StepState, TableReader, analyze, count_rows, plan,
    preview, recipe_files, run_to_file, run_to_file_with, source_failed, stage_sources,
};
pub use recipe::{RECIPE_FORMAT_VERSION, Recipe, Source, Step, StepKind, TableSource};
pub use store::{
    RecipeSummary, StoreError, delete_recipe, export_recipe, import_recipe, is_safe_id,
    list_recipes, load_recipe, load_recipe_with_digest, recipe_path, save_recipe,
};

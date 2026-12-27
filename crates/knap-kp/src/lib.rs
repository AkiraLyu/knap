pub mod classify;
pub mod model;
pub mod solver;

pub use classify::{CharClass, classify_char};
pub use model::{AtomKind, InputAtom, KpAlign, KpConfig};
pub use solver::{
    AtomPlacement, KpLine, KpMetrics, KpResult, solve_greedy, solve_knuth_plass, solve_preformatted,
};

#![allow(unsafe_code)]

//! 合成样本加载及 chmlib 差分读取器。仅作开发依赖，见 `docs/ARCHITECTURE.md` §9。

mod chmlib;
mod fixtures;

pub use chmlib::ChmlibReader;
pub use fixtures::{
    Expected, ExpectedAnchor, ExpectedLink, ExpectedSearch, ExpectedSystem, ExpectedTarget,
    ExpectedToc, Fixture, built_fixtures, fixtures_dir,
};

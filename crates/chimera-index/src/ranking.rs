//! 已于 2026-12 用 corpus-c 金标调优，修改需重新跑留出集评测。
//! 词级 BM25 负责排序，字级补充召回不重复加分。

pub(super) const STABLE_RECALL: f32 = 0.0;
pub(super) const TITLE_TERM: f32 = 2.0;
pub(super) const HEADING_TERM: f32 = 1.5;
pub(super) const SECTION_TERM: f32 = 0.65;
pub(super) const WHOLE: f32 = 1.0;
pub(super) const PREFIX_BOUNDARY: f32 = 0.95;
pub(super) const PREFIX: f32 = 0.65;
pub(super) const SUBSTRING: f32 = 0.4;
pub(super) const OVERVIEW: f32 = 24.0;
pub(super) const PHRASE: f32 = 1.5;
pub(super) const SINGLE_HEADING: f32 = 8.0;
pub(super) const HEADING: f32 = 22.0;
pub(super) const LENGTH_BYTES: f32 = 65536.0;
pub(super) const BM25: f32 = 2.0;
pub(super) const TITLE: f32 = 16.0;
pub(super) const PARENT: f32 = 12.0;
pub(super) const FREQUENCY: f32 = 2.0;

//! 2026-12-12 WP1.4b 用开发集（gold + holdout，118 条）调优；盲测集 gold/test 仅用于最终验收，修改权重需重新评审
//! 词级 BM25 负责排序，字级补充召回不重复加分。

pub(super) const STABLE_RECALL: f32 = 0.0;
pub(super) const TITLE_TERM: f32 = 2.0;
pub(super) const HEADING_TERM: f32 = 1.5;
pub(super) const SECTION_TERM: f32 = 0.65;

// 标题、小标题和上级目录复用同一套匹配强度。
pub(super) const WHOLE: f32 = 1.0;
pub(super) const PREFIX_BOUNDARY: f32 = 0.95;
pub(super) const PREFIX: f32 = 0.65;
pub(super) const SUBSTRING: f32 = 0.4;
pub(super) const OVERVIEW: f32 = 24.0;
pub(super) const PHRASE: f32 = 1.5;
pub(super) const SINGLE_HEADING: f32 = 16.0;
pub(super) const HEADING: f32 = 22.0;
pub(super) const LENGTH_BYTES: f32 = 65536.0;
pub(super) const BM25: f32 = 2.0;
pub(super) const TITLE: f32 = 16.0;
pub(super) const PARENT: f32 = 12.0;
pub(super) const FREQUENCY: f32 = 2.0;

// 短标题同名较多，完整长名称更有辨识度。
pub(super) const NAME_LENGTH: usize = 3;
pub(super) const EXACT_TITLE: f32 = 36.0;

// 双语条目、译名和中英文两侧的覆盖程度。
pub(super) const TRANSLATION: f32 = 4.0;
pub(super) const ENTRY: f32 = 12.0;
pub(super) const BOTH: f32 = 8.0;
pub(super) const ONE_NAME: f32 = 0.45;

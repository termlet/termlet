//! 单选组辅助：竖排单选组留出右边距，以及为选项附上序号元素 ID。
//!
//! - gpui-kit 的 `Radio`（0.7.3、0.8.1 相同）把文字放在宽 100%（`w_full`）的容器里、排在圆点之后，文字容器比
//!   单选项宽出圆点与间距，长到换行的文字在右侧被裁掉一截（例如“AI 与自动化”页的“命中规则时”）。[`vertical`] 在组的
//!   右边留出这段宽度，超出的部分落在组内，文字完整显示。横排的单选组每项按内容排开，不会换行，不用它。
//! - gpui-kit 1.0 起 `RadioGroup` 保留每项自己的元素 ID（不再统一改成序号）；直接把翻译后的文案传给 `.children(...)`
//!   时会以当前语言的文字当 ID，切换语言或调整文案都会变。[`indexed`] 统一按序号（`0usize`、`1usize`……）赋 ID。

use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::{ElementId, SharedString, Styled as _, rems};

/// 默认大小的圆点（1rem）加上它与文字的间距（0.5rem）。
const INDICATOR_AND_GAP: f32 = 1.5;

/// 竖排的单选组（选项文字较长、可能换行时用它）。
pub fn vertical(id: impl Into<ElementId>) -> RadioGroup {
    RadioGroup::vertical(id).pr(rems(INDICATOR_AND_GAP))
}

/// 给一组单选项文案依次附上序号元素 ID（`0usize`、`1usize`……），与界面语言无关。
pub fn indexed<I, S>(labels: I) -> impl Iterator<Item = Radio>
where
    I: IntoIterator<Item = S>,
    S: Into<SharedString>,
{
    labels.into_iter().enumerate().map(|(ix, label)| {
        let label: SharedString = label.into();
        Radio::new(ix).label(label)
    })
}

mod block;
pub mod code;
pub mod diff;
pub(crate) mod fallback;
pub mod markdown;

pub use block::{
    layout_segment, paint_row, BlockLayout, BlockRenderContext, RenderableBlock, RenderedRow,
    RenderedSpan, SemanticBlock,
};
pub use code::{CodeLanguage, IncrementalCodeHighlighter};
pub use diff::{classify_diff_line, DiffLineKind};
pub use markdown::{
    layout_markdown_segment, MarkdownContinuation, MarkdownStreamState, MarkdownUpdate,
    MarkdownUpdateStats, RichKind, RichLine, RichSegment, RichSpan, SemanticDocument,
    StreamPosture, INTERRUPTED_VISIBLE_PREFIX,
};

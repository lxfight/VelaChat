use std::ops::Range;

use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, Rgba, StrikethroughStyle, StyledText,
    UnderlineStyle, div, prelude::*, px, rgb, rgba,
};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::theme::ThemePalette;

#[derive(Debug, Default)]
struct InlineBuffer {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

impl InlineBuffer {
    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn push(&mut self, s: &str, style: Option<HighlightStyle>) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        let end = self.text.len();
        if let Some(st) = style {
            self.highlights.push((start..end, st));
        }
    }

    fn into_styled_text(self) -> StyledText {
        if self.highlights.is_empty() {
            StyledText::new(self.text)
        } else {
            StyledText::new(self.text).with_highlights(self.highlights)
        }
    }
}

enum MdBlock {
    Heading { level: u8, inline: InlineBuffer },
    Paragraph(InlineBuffer),
    Quote(InlineBuffer),
    ListItem { prefix: String, inline: InlineBuffer },
    CodeBlock { lang: String, code: String },
    Rule,
}

/// Renders CommonMark + GFM Markdown (headings, bold/italic/strikethrough, inline code, links,
/// blockquotes, ordered/unordered lists, horizontal rules, and fenced code blocks) into GPUI elements.
pub fn render_markdown(
    source: &str,
    palette: &ThemePalette,
    on_accent_bubble: bool,
) -> AnyElement {
    let blocks = parse_blocks(source, palette, on_accent_bubble);
    if blocks.is_empty() {
        return div().child(source.to_string()).into_any_element();
    }

    let mut root = div().w_full().min_w_0().flex().flex_col().gap(px(5.));

    for block in blocks {
        match block {
            MdBlock::Heading { level, inline } => {
                let size = match level {
                    1 => px(17.),
                    2 => px(15.5),
                    _ => px(14.),
                };
                root = root.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(size)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(inline.into_styled_text()),
                );
            }
            MdBlock::Paragraph(inline) => {
                root = root.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .child(inline.into_styled_text()),
                );
            }
            MdBlock::Quote(inline) => {
                let bg: Rgba = if on_accent_bubble {
                    rgba(0xffffff24)
                } else {
                    palette.quote_bg
                };
                let bar_color: Rgba = if on_accent_bubble {
                    rgb(0xffffff)
                } else {
                    palette.accent
                };
                root = root.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .bg(bg)
                        .border_l_2()
                        .border_color(bar_color)
                        .text_size(px(12.5))
                        .child(inline.into_styled_text()),
                );
            }
            MdBlock::ListItem { prefix, inline } => {
                root = root.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .pl(px(4.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(13.))
                                .child(prefix),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(inline.into_styled_text()),
                        ),
                );
            }
            MdBlock::CodeBlock { lang, code } => {
                let block_bg = if on_accent_bubble {
                    rgba(0x0b112055)
                } else {
                    palette.code_bg
                };
                let block_fg = if on_accent_bubble {
                    rgb(0xf8fafc)
                } else {
                    palette.code_text
                };
                let header_fg = if on_accent_bubble {
                    rgba(0xffffffaa)
                } else {
                    palette.text_muted
                };
                root = root.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(8.))
                        .bg(block_bg)
                        .border_1()
                        .border_color(if on_accent_bubble {
                            rgba(0xffffff28)
                        } else {
                            palette.border
                        })
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .when(!lang.is_empty(), |el| {
                            el.child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .border_b_1()
                                    .border_color(if on_accent_bubble {
                                        rgba(0xffffff1a)
                                    } else {
                                        palette.border_subtle
                                    })
                                    .text_size(px(10.5))
                                    .text_color(header_fg)
                                    .child(lang),
                            )
                        })
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(block_fg)
                                .child(code.trim_end_matches('\n').to_string()),
                        ),
                );
            }
            MdBlock::Rule => {
                root = root.child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(if on_accent_bubble {
                            rgba(0xffffff38)
                        } else {
                            palette.border
                        }),
                );
            }
        }
    }

    root.into_any_element()
}

fn parse_blocks(source: &str, palette: &ThemePalette, on_accent: bool) -> Vec<MdBlock> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(source, opts);
    let mut blocks = Vec::new();

    let mut cur_inline = InlineBuffer::default();
    let mut in_heading: Option<u8> = None;
    let mut in_quote = false;
    let mut in_code_block: Option<(String, String)> = None;
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut in_list_item_prefix: Option<String> = None;

    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut link_depth = 0usize;

    let flush_inline = |blocks: &mut Vec<MdBlock>,
                        buf: &mut InlineBuffer,
                        heading: Option<u8>,
                        quote: bool,
                        list_prefix: &mut Option<String>| {
        if buf.is_empty() {
            return;
        }
        let taken = std::mem::take(buf);
        if let Some(level) = heading {
            blocks.push(MdBlock::Heading {
                level,
                inline: taken,
            });
        } else if let Some(prefix) = list_prefix.take() {
            blocks.push(MdBlock::ListItem {
                prefix,
                inline: taken,
            });
        } else if quote {
            blocks.push(MdBlock::Quote(taken));
        } else {
            blocks.push(MdBlock::Paragraph(taken));
        }
    };

    for ev in parser {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    in_heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        _ => 3,
                    });
                }
                Tag::Paragraph => {
                    if in_list_item_prefix.is_none() {
                        flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    }
                }
                Tag::BlockQuote(_) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    in_quote = true;
                }
                Tag::CodeBlock(kind) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    in_code_block = Some((lang, String::new()));
                }
                Tag::List(start_num) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    list_stack.push(start_num);
                }
                Tag::Item => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    let prefix = match list_stack.last_mut() {
                        Some(Some(num)) => {
                            let s = format!("{num}.");
                            *num += 1;
                            s
                        }
                        _ => "•".to_string(),
                    };
                    in_list_item_prefix = Some(prefix);
                }
                Tag::Strong => bold_depth += 1,
                Tag::Emphasis => italic_depth += 1,
                Tag::Strikethrough => strike_depth += 1,
                Tag::Link { .. } => link_depth += 1,
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(_) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    in_heading = None;
                }
                TagEnd::Paragraph => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                }
                TagEnd::BlockQuote(_) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    in_quote = false;
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, code)) = in_code_block.take() {
                        blocks.push(MdBlock::CodeBlock { lang, code });
                    }
                }
                TagEnd::List(_) => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    list_stack.pop();
                }
                TagEnd::Item => {
                    flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                    in_list_item_prefix = None;
                }
                TagEnd::Strong => bold_depth = bold_depth.saturating_sub(1),
                TagEnd::Emphasis => italic_depth = italic_depth.saturating_sub(1),
                TagEnd::Strikethrough => strike_depth = strike_depth.saturating_sub(1),
                TagEnd::Link => link_depth = link_depth.saturating_sub(1),
                _ => {}
            },
            Event::Text(txt) => {
                if let Some((_, ref mut code_buf)) = in_code_block {
                    code_buf.push_str(&txt);
                } else {
                    let style = current_inline_style(
                        bold_depth > 0,
                        italic_depth > 0,
                        strike_depth > 0,
                        link_depth > 0,
                        palette,
                        on_accent,
                    );
                    cur_inline.push(&txt, style);
                }
            }
            Event::Code(code_txt) => {
                let code_bg = if on_accent {
                    rgba(0xffffff28)
                } else {
                    palette.inline_code_bg
                };
                let style = HighlightStyle {
                    background_color: Some(code_bg.into()),
                    color: if on_accent {
                        Some(rgb(0xffffff).into())
                    } else {
                        Some(palette.accent_text.into())
                    },
                    ..Default::default()
                };
                cur_inline.push(" ", None);
                cur_inline.push(&code_txt, Some(style));
                cur_inline.push(" ", None);
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, ref mut code_buf)) = in_code_block {
                    code_buf.push('\n');
                } else {
                    cur_inline.push("\n", None);
                }
            }
            Event::Rule => {
                flush_inline(&mut blocks, &mut cur_inline, in_heading, in_quote, &mut in_list_item_prefix);
                blocks.push(MdBlock::Rule);
            }
            Event::TaskListMarker(checked) => {
                cur_inline.push(if checked { "[x] " } else { "[ ] " }, None);
            }
            _ => {}
        }
    }

    flush_inline(
        &mut blocks,
        &mut cur_inline,
        in_heading,
        in_quote,
        &mut in_list_item_prefix,
    );
    blocks
}

fn current_inline_style(
    bold: bool,
    italic: bool,
    strike: bool,
    link: bool,
    palette: &ThemePalette,
    on_accent: bool,
) -> Option<HighlightStyle> {
    if !(bold || italic || strike || link) {
        return None;
    }
    Some(HighlightStyle {
        font_weight: bold.then_some(FontWeight::BOLD),
        font_style: italic.then_some(FontStyle::Italic),
        strikethrough: strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        underline: link.then_some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        color: link.then(|| {
            if on_accent {
                rgb(0xe0f2fe).into()
            } else {
                palette.accent_text.into()
            }
        }),
        ..Default::default()
    })
}

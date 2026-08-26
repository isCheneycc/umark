//! Controlled CSS generation from renderer-neutral theme values.

use umark_theme::{MarkdownTypography, QuickLookTheme};

pub(crate) fn quicklook_css(
    light: &QuickLookTheme,
    dark: &QuickLookTheme,
    typography: &MarkdownTypography,
) -> String {
    let light_variables = variables(light);
    let dark_variables = variables(dark);
    format!(
        r#":root{{color-scheme:light dark;{light_variables}}}
@media (prefers-color-scheme: dark){{:root{{{dark_variables}}}}}
*{{box-sizing:border-box}}
html,body{{margin:0;padding:0;min-height:100%;background:var(--page);color:var(--body)}}
body{{font-family:-apple-system,BlinkMacSystemFont,"SF Pro Text","Helvetica Neue",sans-serif;font-size:{body_size}pt;line-height:{body_line}pt;padding:36px 28px}}
.umark-document{{max-width:860px;margin:0 auto;background:var(--content);overflow-wrap:anywhere}}
p{{margin:0 0 {paragraph_spacing}pt}}
h1,h2,h3,h4,h5,h6{{color:var(--heading);margin:{heading_before}pt 0 {heading_after}pt;line-height:1.25}}
h1{{font-size:{h1_size}pt}}h2{{font-size:{h2_size}pt}}h3{{font-size:{h3_size}pt}}h4{{font-size:{h4_size}pt}}h5{{font-size:{h5_size}pt}}h6{{font-size:{h6_size}pt}}
a,.umark-link-inert{{color:var(--link);text-decoration:underline;text-underline-offset:2px;overflow-wrap:anywhere}}
.umark-link-inert,.umark-link-unsupported{{cursor:default}}
blockquote{{margin:0 0 {paragraph_spacing}pt;padding-left:{quote_indent}pt;border-left:3px solid var(--quote-bar);color:var(--secondary)}}
ul,ol{{padding-left:{list_indent}pt}}li{{margin:3px 0}}
.umark-task-item{{list-style:none;position:relative}}.umark-task-marker{{display:inline-block;width:13px;height:13px;margin:0 7px 0 -20px;border:1px solid var(--border);border-radius:3px;vertical-align:-1px}}
.umark-task-marker.checked{{background:var(--task-checked);border-color:var(--task-checked)}}.umark-task-marker.checked::after{{content:"";display:block;width:6px;height:3px;margin:3px 2px;border-left:2px solid var(--content);border-bottom:2px solid var(--content);transform:rotate(-45deg)}}
code,pre{{font-family:ui-monospace,"SFMono-Regular",Menlo,Monaco,Consolas,monospace}}
code{{font-size:{inline_code_size}pt;line-height:{inline_code_line}pt;background:var(--inline-code-bg);color:var(--inline-code-text);border-radius:4px;padding:1px 4px}}
.umark-code{{margin:0 0 {paragraph_spacing}pt;border:1px solid var(--border);border-radius:8px;background:var(--code-bg);overflow:hidden}}
.umark-code-label{{padding:6px {code_padding}pt;border-bottom:1px solid var(--border);color:var(--secondary);font-size:11pt}}
.umark-code pre,.umark-raw pre{{margin:0;padding:{code_padding}pt;overflow-x:auto;white-space:pre}}
.umark-code pre code,.umark-raw pre code{{padding:0;background:transparent;color:var(--code-text);font-size:{code_size}pt;line-height:{code_line}pt}}
.umark-table-scroll{{max-width:100%;overflow-x:auto;margin:0 0 {paragraph_spacing}pt}}table{{border-collapse:collapse;min-width:100%;font-size:{table_size}pt;line-height:{table_line}pt}}th,td{{border:1px solid var(--table-border);padding:{table_padding}pt;text-align:left;vertical-align:top}}th{{background:var(--table-header);font-weight:600}}.align-center{{text-align:center}}.align-right{{text-align:right}}
hr{{border:0;border-top:1px solid var(--border);margin:22px 0}}
.umark-raw,.umark-unsupported,.umark-image-placeholder{{margin:0 0 {paragraph_spacing}pt;border:1px solid var(--border);border-radius:8px;background:var(--code-bg);color:var(--secondary)}}
.umark-unsupported-label{{padding:10px 12px}}.umark-image-placeholder{{display:inline-flex;align-items:flex-start;gap:10px;padding:10px 12px;max-width:100%}}.umark-image-placeholder-icon{{display:inline-grid;place-items:center;flex:0 0 28px;width:28px;height:24px;border:1px solid var(--border);border-radius:5px;color:var(--secondary)}}.umark-image-placeholder-copy{{display:flex;min-width:0;flex-direction:column;gap:2px}}.umark-image-placeholder-copy strong{{color:var(--body);overflow-wrap:anywhere}}.umark-image-placeholder-guidance{{font-size:11pt}}
figure{{margin:0 0 {paragraph_spacing}pt}}img{{display:block;max-width:100%;height:auto}}figcaption{{margin-top:6px;color:var(--secondary);font-size:12pt}}
.umark-truncation{{margin:24px 0 0;padding:12px;border:1px solid var(--border);border-radius:8px;color:var(--secondary)}}
.visually-hidden{{position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0}}
"#,
        body_size = typography.paragraph.size_points,
        body_line = typography.paragraph.line_height,
        paragraph_spacing = typography.paragraph_spacing,
        heading_before = typography.heading_spacing_before,
        heading_after = typography.heading_spacing_after,
        h1_size = typography.heading_1.size_points,
        h2_size = typography.heading_2.size_points,
        h3_size = typography.heading_3.size_points,
        h4_size = typography.heading_4.size_points,
        h5_size = typography.heading_5.size_points,
        h6_size = typography.heading_6.size_points,
        quote_indent = typography.quote_indent,
        list_indent = typography.list_indent,
        inline_code_size = typography.inline_code.size_points,
        inline_code_line = typography.inline_code.line_height,
        code_padding = typography.code_padding,
        code_size = typography.code_block.size_points,
        code_line = typography.code_block.line_height,
        table_size = typography.table.size_points,
        table_line = typography.table.line_height,
        table_padding = typography.table_cell_padding,
    )
}

fn variables(theme: &QuickLookTheme) -> String {
    format!(
        "--page:{};--content:{};--body:{};--secondary:{};--heading:{};--link:{};--border:{};--quote-bar:{};--inline-code-text:{};--inline-code-bg:{};--code-text:{};--code-bg:{};--table-border:{};--table-header:{};--task-checked:{};",
        theme.page_background,
        theme.content_background,
        theme.body_text,
        theme.secondary_text,
        theme.heading_text,
        theme.link,
        theme.border,
        theme.quote_bar,
        theme.inline_code_text,
        theme.inline_code_background,
        theme.code_text,
        theme.code_background,
        theme.table_border,
        theme.table_header_background,
        theme.task_checked,
    )
}

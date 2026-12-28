//! Rich-text compose editor surface.
//!
//! The native desktop build embeds a small local webview (`wry`) over the
//! compose dialog body, and the browser/WASM build overlays a real `<iframe>`
//! over the GPUI canvas. Both run the same lightweight contenteditable editor
//! with the formatting controls used by the reference compose dialog
//! (text style, bold, italic, underline, link, ordered/unordered list and
//! clear formatting). The resulting HTML is read back before sending.

use gpui_fluent_ui::{App, Bounds, Pixels, Window};
use std::sync::Arc;

#[derive(Clone)]
pub struct EditorSpec {
    pub revision: u64,
    pub initial_html: Arc<str>,
    pub dark: bool,
}

/// True when a real editor surface can be used for this window. Headless GPUI
/// windows (the screenshot/capture harness) have no browser surface, so the
/// compose dialog falls back to the plain multi-line text area.
pub fn available(window: &Window) -> bool {
    platform::available(window)
}

/// Position (or create) the editor surface at the given logical bounds.
pub fn sync_surface(
    spec: EditorSpec,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let inner = RectF::from_bounds(bounds);
    if !inner.is_visible() {
        hide();
        return;
    }
    platform::sync(spec, inner, window, cx);
}

pub fn hide() {
    platform::hide();
}

/// Restore keyboard focus from the embedded rich-editor webview to the GPUI
/// window when the user clicks a regular control (input, checkbox, button).
pub fn focus_parent_window() {
    platform::focus_parent_window();
}

/// Current editor HTML. Returns `None` if the surface could not be read yet
/// (for example before its initial document has loaded).
pub fn html() -> Option<String> {
    platform::html().map(|html| sanitize_compose_html(&html))
}

/// Sanitize composer HTML before it is sent. Uses the existing `ammonia`
/// crate (the same HTML sanitiser stack used by the preview) with the rich
/// text formatting tags plus embedded data/CID images allowed.
pub(crate) fn sanitize_compose_html(html: &str) -> String {
    let mut builder = ammonia::Builder::new();
    builder.add_url_schemes(&["data", "cid"]);
    builder.add_tag_attributes("blockquote", &["type", "cite"]);
    builder.add_tag_attributes("a", &["target", "title"]);
    builder.add_tag_attributes("img", &["alt", "width", "height"]);
    builder.attribute_filter(|element, attribute, value| {
        let lower = value.trim_start().to_ascii_lowercase();
        if attribute == "href" && lower.starts_with("data:") {
            return None;
        }
        if attribute == "src" && lower.starts_with("data:") {
            let allowed = lower.starts_with("data:image/png;base64,")
                || lower.starts_with("data:image/jpeg;base64,")
                || lower.starts_with("data:image/jpg;base64,")
                || lower.starts_with("data:image/gif;base64,")
                || lower.starts_with("data:image/webp;base64,");
            if !allowed {
                return None;
            }
        }
        if element == "img" && attribute == "src" && (lower.starts_with("javascript:") || lower.starts_with("vbscript:")) {
            return None;
        }
        Some(value.to_string().into())
    });
    builder.clean(html).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn from_bounds(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            w: f32::from(bounds.size.width),
            h: f32::from(bounds.size.height),
        }
    }
    fn is_visible(self) -> bool {
        self.w > 1.0 && self.h > 1.0
    }
}

const EDITOR_TEMPLATE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data: blob: http: https: cid:; script-src 'nonce-smtp4dev-editor'; connect-src 'none'; base-uri 'none'; form-action 'none'"><style>
:root { color-scheme: light; }
html, body { margin:0; padding:0; width:100%; height:100%; overflow:hidden; background:#fff; color:#1b1b1b; font-family:'Segoe UI',system-ui,-apple-system,sans-serif; font-size:14px; }
body.dark { color-scheme: dark; background:#292929; color:#f5f5f5; }
#wrap { display:flex; flex-direction:column; width:100%; height:100%; box-sizing:border-box; border:1px solid #d1d1d1; border-radius:4px; background:#fff; overflow:hidden; }
body.dark #wrap { border-color:#5d5d5d; background:#292929; }
#toolbar { display:flex; flex-wrap:wrap; align-items:center; gap:2px; padding:4px 6px; border-bottom:1px solid #e5e5e5; background:#fafafa; min-height:34px; box-sizing:border-box; user-select:none; }
body.dark #toolbar { border-color:#3f3f3f; background:#333; }
#toolbar select, #toolbar button { font:inherit; color:inherit; background:transparent; border:1px solid transparent; border-radius:3px; min-width:28px; height:26px; padding:0 6px; cursor:pointer; }
#toolbar select { width:88px; }
#toolbar button:hover, #toolbar select:hover { background:#e9e9e9; border-color:#d0d0d0; }
body.dark #toolbar button:hover, body.dark #toolbar select:hover { background:#454545; border-color:#5a5a5a; }
#toolbar button.active { background:#dbeafe; border-color:#93c5fd; }
body.dark #toolbar button.active { background:#1f3a5f; border-color:#3b6ea5; }
#toolbar .sep { width:1px; height:18px; background:#ddd; margin:0 4px; }
body.dark #toolbar .sep { background:#4a4a4a; }
#linkrow { display:none; align-items:center; gap:4px; padding:4px 6px; border-bottom:1px solid #e5e5e5; background:#f6f6f6; }
body.dark #linkrow { border-color:#3f3f3f; background:#303030; }
#linkrow.open { display:flex; }
#linkurl { flex:1; font:inherit; padding:2px 6px; height:24px; box-sizing:border-box; border:1px solid #c8c8c8; border-radius:3px; background:#fff; color:#1b1b1b; }
body.dark #linkurl { background:#1f1f1f; color:#f5f5f5; border-color:#5a5a5a; }
#linkrow button { font:inherit; height:24px; padding:0 8px; border:1px solid #c8c8c8; border-radius:3px; background:#fff; color:#1b1b1b; cursor:pointer; }
body.dark #linkrow button { background:#3a3a3a; color:#f5f5f5; border-color:#5a5a5a; }
#editor { flex:1; min-height:0; overflow-y:auto; padding:10px 12px; outline:none; line-height:1.45; word-wrap:break-word; }
#editor:empty:before { content: attr(data-placeholder); color:#8a8a8a; pointer-events:none; }
#editor h1 { font-size:24px; margin:8px 0; }
#editor h2 { font-size:20px; margin:8px 0; }
#editor h3 { font-size:16px; margin:8px 0; }
#editor blockquote { border-left:3px solid #bbb; margin:6px 0; padding-left:10px; color:#555; }
body.dark #editor blockquote { border-color:#666; color:#bbb; }
#editor pre, #editor code { font-family:Consolas,'JetBrains Mono NL',monospace; background:#f3f3f3; }
body.dark #editor pre, body.dark #editor code { background:#3a3a3a; }
#editor a { color:#0f6cbd; }
body.dark #editor a { color:#62abf5; }
#editor img { max-width:100%; height:auto; }
#editor.dragover { outline:2px dashed #0f6cbd; outline-offset:-2px; }
body.dark #editor.dragover { outline-color:#62abf5; }
#toolbar button:disabled { opacity:.35; cursor:default; }
</style></head>
<body class="__BODY_CLASS__">
<div id="wrap">
<div id="toolbar">
<select id="block" title="Text style" aria-label="Text style">
<option value="p">Normal</option>
<option value="h1">Heading 1</option>
<option value="h2">Heading 2</option>
<option value="h3">Heading 3</option>
</select>
<span class="sep"></span>
<button type="button" data-cmd="bold" title="Bold" aria-label="Bold"><b>B</b></button>
<button type="button" data-cmd="italic" title="Italic" aria-label="Italic"><i>I</i></button>
<button type="button" data-cmd="underline" title="Underline" aria-label="Underline"><u>U</u></button>
<button type="button" id="linkbtn" title="Insert link" aria-label="Insert link">&#128279;</button>
<span class="sep"></span>
<button type="button" data-cmd="insertOrderedList" title="Numbered list" aria-label="Numbered list">1.</button>
<button type="button" data-cmd="insertUnorderedList" title="Bulleted list" aria-label="Bulleted list">&#8226;</button>
<span class="sep"></span>
<button type="button" id="cleanbtn" title="Clear formatting" aria-label="Clear formatting">T<sub>x</sub></button>
<span class="sep"></span>
<button type="button" id="undobtn" title="Undo (Ctrl+Z)" aria-label="Undo">&#8630;</button>
<button type="button" id="redobtn" title="Redo (Ctrl+Y)" aria-label="Redo">&#8631;</button>
</div>
<div id="linkrow"><input id="linkurl" type="url" placeholder="https://example.com" aria-label="Link URL"><button type="button" id="linkapply">Apply</button><button type="button" id="linkcancel">Cancel</button></div>
<div id="editor" contenteditable="true" role="textbox" aria-multiline="true" spellcheck="false" data-placeholder="Write your message..."></div>
</div>
<script nonce="smtp4dev-editor">
(function(){
 const editor = document.getElementById('editor');
 const block = document.getElementById('block');
 const linkrow = document.getElementById('linkrow');
 const linkurl = document.getElementById('linkurl');
 const undobtn = document.getElementById('undobtn');
 const redobtn = document.getElementById('redobtn');
 let savedRange = null;
 const initialHtml = __INITIAL_JSON__;
 let historyEntries = [];
 let historyIndex = 0;
 let historyTimer = null;
 let applyingHistory = false;
 let historyDirty = false;

 function post() {
   const html = editor.innerHTML;
   if (window.ipc && window.ipc.postMessage) {
     try { window.ipc.postMessage(JSON.stringify({type:'compose-html', html: html})); } catch (e) {}
   }
   if (window.parent && window.parent !== window) {
     try { window.parent.postMessage({type:'smtp4dev-compose-html', html: html}, '*'); } catch (e) {}
   }
 }
 function updateHistoryButtons() {
   if (undobtn) undobtn.disabled = historyIndex <= 0 && !historyDirty;
   if (redobtn) redobtn.disabled = historyDirty || historyIndex >= historyEntries.length - 1;
 }
 function snapshotNow() {
   if (applyingHistory) return;
   if (historyTimer !== null) { clearTimeout(historyTimer); historyTimer = null; }
   const html = editor.innerHTML;
   if (historyEntries[historyIndex] !== html) {
     historyEntries = historyEntries.slice(0, historyIndex + 1);
     historyEntries.push(html);
     if (historyEntries.length > 100) historyEntries.shift();
     historyIndex = historyEntries.length - 1;
   }
   historyDirty = false;
   updateHistoryButtons();
 }
 function scheduleSnapshot() {
   if (historyTimer !== null) clearTimeout(historyTimer);
   historyTimer = setTimeout(snapshotNow, 300);
 }
 function placeCaretAtEnd() {
   const range = document.createRange();
   range.selectNodeContents(editor);
   range.collapse(false);
   const sel = window.getSelection();
   if (sel) { sel.removeAllRanges(); sel.addRange(range); }
 }
 function restoreHistory(index) {
   if (index < 0 || index >= historyEntries.length) return;
   applyingHistory = true;
   editor.innerHTML = historyEntries[index];
   historyIndex = index;
   applyingHistory = false;
   historyDirty = false;
   placeCaretAtEnd();
   saveSelection();
   post();
   updateToolbar();
   updateHistoryButtons();
 }
 function undo() {
   if (historyTimer !== null || historyDirty) snapshotNow();
   if (historyIndex > 0) restoreHistory(historyIndex - 1);
 }
 function redo() {
   if (historyTimer !== null || historyDirty) snapshotNow();
   if (historyIndex < historyEntries.length - 1) restoreHistory(historyIndex + 1);
 }
 function selectionInside() {
   const sel = window.getSelection();
   if (!sel || sel.rangeCount === 0) return false;
   const r = sel.getRangeAt(0);
   return editor.contains(r.commonAncestorContainer);
 }
 function saveSelection() {
   const sel = window.getSelection();
   if (sel && sel.rangeCount > 0 && selectionInside()) {
     savedRange = sel.getRangeAt(0).cloneRange();
   }
 }
 function restoreSelection() {
   if (!savedRange) return;
   const sel = window.getSelection();
   if (!sel) return;
   sel.removeAllRanges();
   sel.addRange(savedRange);
 }
 function focusEditor() {
   editor.focus();
   if (savedRange) { restoreSelection(); }
   else if (!selectionInside()) { placeCaretAtEnd(); }
 }
 function exec(cmd, value) {
   snapshotNow();
   focusEditor();
   try {
     if (value === undefined) { document.execCommand(cmd, false); }
     else { document.execCommand(cmd, false, value); }
   } catch (e) {}
   snapshotNow();
   saveSelection();
   post();
   updateToolbar();
 }
 function insertHtmlWithHistory(html) {
   snapshotNow();
   focusEditor();
   try { document.execCommand('insertHTML', false, html); } catch (e) {}
   snapshotNow();
   saveSelection();
   post();
   updateToolbar();
 }
 function insertTextWithHistory(text) {
   snapshotNow();
   focusEditor();
   try { document.execCommand('insertText', false, text); } catch (e) {}
   snapshotNow();
   saveSelection();
   post();
   updateToolbar();
 }
 const allowedTags = {P:1,BR:1,DIV:1,SPAN:1,STRONG:1,B:1,EM:1,I:1,U:1,S:1,STRIKE:1,DEL:1,INS:1,BLOCKQUOTE:1,CITE:1,PRE:1,CODE:1,H1:1,H2:1,H3:1,H4:1,H5:1,H6:1,UL:1,OL:1,LI:1,A:1,IMG:1,TABLE:1,THEAD:1,TBODY:1,TFOOT:1,TR:1,TD:1,TH:1,HR:1,SUB:1,SUP:1,CENTER:1,SMALL:1};
 const allowedAttrs = {A:['href','title'],IMG:['src','alt','width','height'],OL:['start'],TD:['colspan','rowspan'],TH:['colspan','rowspan'],BLOCKQUOTE:['type','cite']};
 function safeUrl(value, isImage) {
   const v = String(value || '').trim();
   if (!v) return '';
   if (/^(https?:|mailto:|tel:|cid:)/i.test(v)) return v;
   if (/^#/.test(v)) return v;
   if (isImage && /^data:image\/(png|jpe?g|gif|webp);base64,/i.test(v)) return v;
   if (/^[a-z][a-z0-9+.-]*:/i.test(v)) return '';
   if (isImage) return '';
   return 'https://' + v;
 }
 function sanitizePastedHtml(html) {
   const parsed = new DOMParser().parseFromString(String(html || ''), 'text/html');
   const blocked = {SCRIPT:1,STYLE:1,META:1,LINK:1,TITLE:1,BASE:1,IFRAME:1,OBJECT:1,EMBED:1,SVG:1,MATH:1,TEMPLATE:1,FORM:1,INPUT:1,BUTTON:1,TEXTAREA:1,SELECT:1,CANVAS:1,AUDIO:1,VIDEO:1,SOURCE:1};
   function walk(parent) {
     const children = Array.from(parent.childNodes);
     for (const node of children) {
       if (node.nodeType === 3) {
         if (parent.ownerDocument !== document) {
           parent.replaceChild(document.createTextNode(node.nodeValue || ''), node);
         }
         continue;
       }
       if (node.nodeType !== 1) { node.remove(); continue; }
       const tag = node.tagName.toUpperCase();
       if (blocked[tag]) { node.remove(); continue; }
       walk(node);
       if (!allowedTags[tag]) {
         while (node.firstChild) parent.insertBefore(node.firstChild, node);
         parent.removeChild(node);
         continue;
       }
       const attrs = allowedAttrs[tag] || [];
       for (const attr of Array.from(node.attributes)) {
         const name = attr.name.toLowerCase();
         if (!attrs.includes(name)) { node.removeAttribute(attr.name); continue; }
         if (name === 'href') {
           const value = safeUrl(attr.value, false);
           if (value) node.setAttribute('href', value); else node.removeAttribute(attr.name);
         } else if (name === 'src') {
           const value = safeUrl(attr.value, true);
           if (value) node.setAttribute('src', value); else node.removeAttribute(attr.name);
         }
       }
       if (tag === 'IMG' && !node.getAttribute('src')) { node.remove(); continue; }
       if (tag === 'A') { node.setAttribute('rel', 'noopener noreferrer'); }
     }
   }
   walk(parsed.body);
   const container = document.createElement('div');
   container.appendChild(document.importNode(parsed.body, true));
   return container.innerHTML;
 }
 function insertImageFiles(files) {
   const range = savedRange ? savedRange.cloneRange() : null;
   for (const file of files) {
     if (!file || !/^image\//i.test(file.type || '') || file.size > 10 * 1024 * 1024) continue;
     const reader = new FileReader();
     reader.onload = function() {
       const data = String(reader.result || '');
       if (!data) return;
       focusEditor();
       if (range) {
         const sel = window.getSelection();
         if (sel) { sel.removeAllRanges(); sel.addRange(range); }
       }
       const alt = String(file.name || 'image').replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
       insertHtmlWithHistory('<img src="' + data.replace(/"/g, '&quot;') + '" alt="' + alt + '" />');
     };
     reader.readAsDataURL(file);
   }
 }
 function normalizeBlock(v) {
   return String(v || '').toLowerCase().replace(/[<>]/g, '');
 }
 function updateToolbar() {
   for (const btn of document.querySelectorAll('#toolbar button[data-cmd]')) {
     const cmd = btn.getAttribute('data-cmd');
     try { btn.classList.toggle('active', document.queryCommandState(cmd)); } catch (e) {}
   }
   let blockVal = 'p';
   try {
     const v = normalizeBlock(document.queryCommandValue('formatBlock'));
     if (v === 'h1' || v === 'h2' || v === 'h3') blockVal = v;
   } catch (e) {}
   block.value = blockVal;
 }
 for (const btn of document.querySelectorAll('#toolbar button[data-cmd]')) {
   btn.addEventListener('mousedown', function(e){ e.preventDefault(); saveSelection(); });
   btn.addEventListener('click', function(e){ e.preventDefault(); exec(btn.getAttribute('data-cmd')); });
 }
 block.addEventListener('mousedown', saveSelection);
 block.addEventListener('focus', saveSelection);
 block.addEventListener('change', function(){ exec('formatBlock', '<' + block.value + '>'); });
 document.getElementById('linkbtn').addEventListener('mousedown', function(e){ e.preventDefault(); saveSelection(); });
 document.getElementById('linkbtn').addEventListener('click', function(e){
   e.preventDefault(); saveSelection();
   linkrow.classList.add('open'); linkurl.value = ''; linkurl.focus();
 });
 function applyLink() {
   const url = linkurl.value.trim();
   linkrow.classList.remove('open');
   if (!url) { focusEditor(); return; }
   const safe = /^(https?:|mailto:|#)/i.test(url) ? url : 'https://' + url;
   snapshotNow();
   focusEditor();
   const sel = window.getSelection();
   if (sel && sel.rangeCount > 0 && !sel.getRangeAt(0).collapsed) {
     document.execCommand('createLink', false, safe);
   } else {
     document.execCommand('insertHTML', false, '<a href="' + safe.replace(/"/g, '&quot;') + '">' + safe.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;') + '</a>');
   }
   snapshotNow();
   saveSelection(); post(); updateToolbar();
 }
 document.getElementById('linkapply').addEventListener('click', applyLink);
 document.getElementById('linkurl').addEventListener('keydown', function(e){ if (e.key === 'Enter') { e.preventDefault(); applyLink(); } });
 document.getElementById('linkcancel').addEventListener('click', function(){ linkrow.classList.remove('open'); focusEditor(); });
 document.getElementById('cleanbtn').addEventListener('mousedown', function(e){ e.preventDefault(); saveSelection(); });
 document.getElementById('cleanbtn').addEventListener('click', function(e){
   e.preventDefault();
   snapshotNow();
   focusEditor();
   try { document.execCommand('removeFormat'); document.execCommand('unlink'); document.execCommand('formatBlock', false, '<p>'); } catch (err) {}
   snapshotNow();
   saveSelection(); post(); updateToolbar();
 });
 undobtn.addEventListener('mousedown', function(e){ e.preventDefault(); });
 undobtn.addEventListener('click', function(e){ e.preventDefault(); undo(); });
 redobtn.addEventListener('mousedown', function(e){ e.preventDefault(); });
 redobtn.addEventListener('click', function(e){ e.preventDefault(); redo(); });
 editor.addEventListener('keydown', function(e){
   if ((e.ctrlKey || e.metaKey) && !e.altKey) {
     const key = String(e.key || '').toLowerCase();
     if (key === 'z') { e.preventDefault(); if (e.shiftKey) redo(); else undo(); }
     else if (key === 'y') { e.preventDefault(); redo(); }
   }
 });
 editor.addEventListener('paste', function(e){
   const cd = e.clipboardData;
   if (!cd) return;
   const files = Array.from(cd.files || []).filter(function(f){ return /^image\//i.test(f.type || ''); });
   if (files.length) { e.preventDefault(); saveSelection(); insertImageFiles(files); return; }
   const html = cd.getData('text/html');
   const text = cd.getData('text/plain');
   if (html) { e.preventDefault(); insertHtmlWithHistory(sanitizePastedHtml(html)); }
   else if (text) { e.preventDefault(); insertTextWithHistory(text); }
 });
 editor.addEventListener('dragover', function(e){
   e.preventDefault();
   if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
   editor.classList.add('dragover');
 });
 editor.addEventListener('dragleave', function(){ editor.classList.remove('dragover'); });
 editor.addEventListener('drop', function(e){
   e.preventDefault();
   editor.classList.remove('dragover');
   const dt = e.dataTransfer;
   if (!dt) return;
   if (document.caretRangeFromPoint) {
     const range = document.caretRangeFromPoint(e.clientX, e.clientY);
     if (range) {
       const sel = window.getSelection();
       if (sel) { sel.removeAllRanges(); sel.addRange(range); }
       saveSelection();
     }
   }
   const files = Array.from(dt.files || []).filter(function(f){ return /^image\//i.test(f.type || ''); });
   if (files.length) { insertImageFiles(files); return; }
   const html = dt.getData('text/html');
   const text = dt.getData('text/plain');
   if (html) insertHtmlWithHistory(sanitizePastedHtml(html));
   else if (text) insertTextWithHistory(text);
 });
 editor.addEventListener('input', function(){ historyDirty = true; updateHistoryButtons(); post(); saveSelection(); updateToolbar(); scheduleSnapshot(); });
 editor.addEventListener('keyup', function(){ saveSelection(); updateToolbar(); });
 editor.addEventListener('mouseup', function(){ saveSelection(); updateToolbar(); });
 document.addEventListener('selectionchange', function(){ saveSelection(); updateToolbar(); });
 editor.innerHTML = sanitizePastedHtml(initialHtml);
 historyEntries = [editor.innerHTML];
 historyIndex = 0;
 historyDirty = false;
 updateHistoryButtons();
 post();
})();
</script>
</body></html>"#;

pub(crate) fn editor_document(initial_html: &str, dark: bool) -> String {
    let json = serde_json::to_string(initial_html)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('<', "\\u003c");
    EDITOR_TEMPLATE
        .replace("__INITIAL_JSON__", &json)
        .replace("__BODY_CLASS__", if dark { "dark" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::editor_document;

    #[test]
    fn editor_document_has_reference_formatting_controls() {
        let doc = editor_document("", false);
        for marker in [
            "data-cmd=\"bold\"",
            "data-cmd=\"italic\"",
            "data-cmd=\"underline\"",
            "id=\"linkbtn\"",
            "data-cmd=\"insertOrderedList\"",
            "data-cmd=\"insertUnorderedList\"",
            "id=\"cleanbtn\"",
            "id=\"block\"",
            "id=\"undobtn\"",
            "id=\"redobtn\"",
            "contenteditable=\"true\"",
        ] {
            assert!(doc.contains(marker), "missing rich editor control: {marker}");
        }
        assert!(doc.contains("sanitizePastedHtml"));
        assert!(doc.contains("insertImageFiles"));
        assert!(doc.contains("Content-Security-Policy"));
        assert!(doc.contains("script-src 'nonce-smtp4dev-editor'"));
        assert!(doc.contains("<script nonce=\"smtp4dev-editor\">"));
    }

    #[test]
    fn editor_document_escapes_initial_html_in_script_context() {
        let doc = editor_document("</script><script>alert('x')</script>", true);
        assert!(!doc.contains("</script><script>alert"));
        assert!(doc.contains("\\u003c/script"));
        assert!(doc.contains("<body class=\"dark\">"));
    }

    #[test]
    fn compose_html_is_sanitized_before_sending() {
        let cleaned = super::sanitize_compose_html(
            "<p onclick=\"evil()\">Hello <script>alert(1)</script><b>bold</b><a href=\"javascript:evil()\">bad</a><img src=\"data:image/png;base64,AAAA\" onerror=\"x()\"></p>",
        );
        assert!(cleaned.contains("<b>bold</b>"));
        assert!(!cleaned.to_ascii_lowercase().contains("script"));
        assert!(!cleaned.to_ascii_lowercase().contains("onclick"));
        assert!(!cleaned.to_ascii_lowercase().contains("javascript:"));
        assert!(!cleaned.to_ascii_lowercase().contains("onerror"));
        assert!(cleaned.contains("data:image/png;base64,AAAA"));
    }

    #[test]
    fn compose_html_rejects_non_image_data_and_event_handlers() {
        let cleaned = super::sanitize_compose_html(
            "<p><font color=\"red\">legacy</font><big>big</big><a href=\"data:text/html,evil\">link</a><img src=\"data:image/svg+xml;base64,AAAA\" onerror=\"x()\"></p>",
        );
        let lower = cleaned.to_ascii_lowercase();
        assert!(!lower.contains("font"));
        assert!(!lower.contains("onerror"));
        assert!(!lower.contains("data:text/html"));
        assert!(!lower.contains("data:image/svg+xml"));
    }

    #[test]
    fn editor_document_sanitizes_initial_html_before_innerhtml_assignment() {
        let doc = editor_document("<img src=x onerror=alert(1)>", false);
        let assign = doc.find("editor.innerHTML = sanitizePastedHtml(initialHtml);").expect("sanitised assignment");
        let declaration = doc.find("const initialHtml = ").expect("initial declaration");
        assert!(declaration < assign);
        assert!(!doc.contains("editor.innerHTML = initialHtml"));
    }
}

#[cfg(target_arch = "wasm32")]
mod platform {
    use super::*;
    use std::cell::RefCell;
    use wasm_bindgen::JsCast as _;
    use web_sys::{Document, HtmlElement, HtmlIFrameElement};

    struct WebSurface {
        container: HtmlElement,
        iframe: HtmlIFrameElement,
        revision: u64,
        dark: bool,
        initial_html: Arc<str>,
    }

    thread_local! {
        static SURFACE: RefCell<Option<WebSurface>> = const { RefCell::new(None) };
    }

    pub(super) fn available(_window: &Window) -> bool {
        true
    }

    fn set_style(el: &HtmlElement, name: &str, value: &str) {
        let _ = el.style().set_property(name, value);
    }

    fn create_surface(document: &Document, body: &HtmlElement) -> Option<WebSurface> {
        let container = document.create_element("div").ok()?.dyn_into::<HtmlElement>().ok()?;
        container.set_id("smtp4dev-compose-editor");
        let iframe = document.create_element("iframe").ok()?.dyn_into::<HtmlIFrameElement>().ok()?;
        iframe.set_attribute("title", "Rich text message editor").ok()?;
        iframe.set_attribute("frameborder", "0").ok()?;
        iframe.set_attribute("sandbox", "allow-scripts allow-same-origin").ok()?;
        set_style(&container, "position", "fixed");
        set_style(&container, "overflow", "hidden");
        set_style(&container, "z-index", "2147483001");
        set_style(&container, "pointer-events", "auto");
        set_style(&container, "background", "transparent");
        set_style(&container, "box-sizing", "border-box");
        set_style(&iframe, "width", "100%");
        set_style(&iframe, "height", "100%");
        set_style(&iframe, "border", "0");
        set_style(&iframe, "display", "block");
        set_style(&iframe, "background", "transparent");
        container.append_child(&iframe).ok()?;
        body.append_child(&container).ok()?;
        Some(WebSurface {
            container,
            iframe,
            revision: 0,
            dark: false,
            initial_html: Arc::from(""),
        })
    }

    pub(super) fn sync(spec: EditorSpec, inner: RectF, _window: &mut Window, _cx: &mut App) {
        let Some(window) = web_sys::window() else { return };
        let Some(document) = window.document() else { return };
        let Some(body) = document.body() else { return };
        SURFACE.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = create_surface(&document, &body);
            }
            let Some(surface) = slot.as_mut() else { return };
            set_style(&surface.container, "display", "block");
            set_style(&surface.container, "left", &format!("{}px", inner.x));
            set_style(&surface.container, "top", &format!("{}px", inner.y));
            set_style(&surface.container, "width", &format!("{}px", inner.w));
            set_style(&surface.container, "height", &format!("{}px", inner.h));
            if surface.revision != spec.revision {
                surface.revision = spec.revision;
                surface.dark = spec.dark;
                surface.initial_html = spec.initial_html.clone();
                let doc = editor_document(&spec.initial_html, spec.dark);
                let _ = surface.iframe.set_attribute("srcdoc", &doc);
            } else if surface.dark != spec.dark {
                surface.dark = spec.dark;
                if let Some(doc) = surface.iframe.content_document() {
                    if let Some(body) = doc.body() {
                        body.set_class_name(if spec.dark { "dark" } else { "" });
                    }
                }
            }
        });
    }

    pub(super) fn hide() {
        SURFACE.with(|slot| {
            if let Some(surface) = slot.borrow().as_ref() {
                set_style(&surface.container, "display", "none");
            }
        });
    }

    pub(super) fn focus_parent_window() {}

    pub(super) fn html() -> Option<String> {
        SURFACE.with(|slot| {
            let slot = slot.borrow();
            let surface = slot.as_ref()?;
            if let Some(doc) = surface.iframe.content_document() {
                if let Some(editor) = doc.get_element_by_id("editor") {
                    return Some(editor.inner_html());
                }
            }
            Some(surface.initial_html.to_string())
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod platform {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder};

    static LATEST_HTML: Mutex<String> = Mutex::new(String::new());
    static PARENT_HWND: AtomicIsize = AtomicIsize::new(0);

    struct NativeSurface {
        webview: WebView,
        revision: u64,
        dark: bool,
        bounds: Option<(i32, i32, i32, i32)>,
        visible: bool,
    }

    struct NativeState {
        surface: Option<NativeSurface>,
        failed: bool,
    }

    thread_local! {
        static STATE: RefCell<NativeState> = const {
            RefCell::new(NativeState { surface: None, failed: false })
        };
    }

    pub(super) fn available(window: &Window) -> bool {
        use raw_window_handle::HasWindowHandle;
        if failed() {
            return false;
        }
        HasWindowHandle::window_handle(window).is_ok()
    }

    fn failed() -> bool {
        STATE.with(|state| state.borrow().failed)
    }

    fn physical_rect(rect: RectF, scale: f32) -> Rect {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let x = (rect.x * scale).round() as i32;
        let y = (rect.y * scale).round() as i32;
        let w = ((rect.w * scale).round() as i32).max(1);
        let h = ((rect.h * scale).round() as i32).max(1);
        Rect {
            position: PhysicalPosition::new(x, y).into(),
            size: PhysicalSize::new(w as u32, h as u32).into(),
        }
    }

    pub(super) fn sync(
        spec: EditorSpec,
        inner: RectF,
        window: &mut Window,
        _cx: &mut App,
    ) {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = HasWindowHandle::window_handle(window) {
                if let RawWindowHandle::Win32(win) = handle.as_raw() {
                    PARENT_HWND.store(win.hwnd.get() as isize, Ordering::SeqCst);
                }
            }
        }
        let scale = window.scale_factor();
        let rect = physical_rect(inner, scale);
        let tuple = (
            (inner.x * scale).round() as i32,
            (inner.y * scale).round() as i32,
            ((inner.w * scale).round() as i32).max(1),
            ((inner.h * scale).round() as i32).max(1),
        );
        STATE.with(|slot| {
            let mut state = slot.borrow_mut();
            if state.failed {
                return;
            }
            if state.surface.is_none() {
                let initial_html = spec.initial_html.clone();
                let doc = editor_document(&initial_html, spec.dark);
                if let Ok(mut latest) = LATEST_HTML.lock() {
                    *latest = initial_html.to_string();
                }
                let builder = WebViewBuilder::new()
                    .with_html(doc)
                    .with_bounds(rect)
                    .with_visible(true)
                    .with_hotkeys_zoom(false)
                    .with_devtools(cfg!(debug_assertions))
                    .with_navigation_handler(|url| {
                        let lower = url.to_ascii_lowercase();
                        lower == "about:blank"
                            || lower.starts_with("about:")
                            || lower.starts_with("data:")
                            || lower.starts_with("blob:")
                    })
                    .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                    .with_ipc_handler(|request| {
                        let body = request.body();
                        if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
                            if value.get("type").and_then(|v| v.as_str()) == Some("compose-html") {
                                if let Some(html) = value.get("html").and_then(|v| v.as_str()) {
                                    if let Ok(mut latest) = LATEST_HTML.lock() {
                                        *latest = html.to_string();
                                    }
                                }
                            }
                        }
                    });
                match builder.build_as_child(window) {
                    Ok(webview) => {
                        let _ = webview.set_bounds(rect);
                        let _ = webview.set_visible(true);
                        state.surface = Some(NativeSurface {
                            webview,
                            revision: spec.revision,
                            dark: spec.dark,
                            bounds: Some(tuple),
                            visible: true,
                        });
                    }
                    Err(error) => {
                        state.failed = true;
                        eprintln!("[ui] Rich text editor unavailable, using fallback text area: {error}");
                        window.refresh();
                    }
                }
                return;
            }
            let surface = state.surface.as_mut().expect("surface exists");
            if surface.revision != spec.revision {
                surface.revision = spec.revision;
                surface.dark = spec.dark;
                if let Ok(mut latest) = LATEST_HTML.lock() {
                    *latest = spec.initial_html.to_string();
                }
                let doc = editor_document(&spec.initial_html, spec.dark);
                let _ = surface.webview.load_html(&doc);
            } else if surface.dark != spec.dark {
                surface.dark = spec.dark;
                let script = format!(
                    "if (document.body) document.body.classList.toggle('dark', {});",
                    if spec.dark { "true" } else { "false" }
                );
                let _ = surface.webview.evaluate_script(&script);
            }
            if surface.bounds != Some(tuple) {
                surface.bounds = Some(tuple);
                let _ = surface.webview.set_bounds(rect);
            }
            if !surface.visible {
                surface.visible = true;
                let _ = surface.webview.set_visible(true);
            }
        });
    }

    pub(super) fn hide() {
        STATE.with(|slot| {
            if let Some(surface) = slot.borrow_mut().surface.as_mut() {
                if surface.visible {
                    surface.visible = false;
                    let _ = surface.webview.set_visible(false);
                }
            }
        });
    }

    pub(super) fn focus_parent_window() {
        #[cfg(windows)]
        {
            let hwnd = PARENT_HWND.load(Ordering::SeqCst);
            if hwnd != 0 {
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd as _);
                }
            }
        }
    }

    pub(super) fn html() -> Option<String> {
        LATEST_HTML.lock().ok().map(|value| value.clone())
    }
}

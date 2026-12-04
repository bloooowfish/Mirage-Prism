use std::fmt::Write as _;

use crate::editor::shopping::{
    ShoppingItemKind, ShoppingList, SortedDyeRow, SortedItemStainRow, SortedMaterialRow,
    scope_label, sorted_dye_rows, sorted_item_stain_rows, sorted_material_rows,
};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;

const HTML_STYLE: &str = r#"
:root{color-scheme:light dark;--bg:#f5f6f8;--card:#fff;--fg:#1c2128;--muted:#636c76;--line:#d8dee4;--accent:#3b82f6;--done:#94a3b8;--hover:#f0f4fa;--bar:#e2e8f0}
@media(prefers-color-scheme:dark){:root{--bg:#0f131a;--card:#171d27;--fg:#e6edf3;--muted:#8b949e;--line:#2b3443;--accent:#60a5fa;--done:#64748b;--hover:#1e2634;--bar:#263042}}
*{box-sizing:border-box}
body{margin:0;padding:24px 16px 56px;font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI","Malgun Gothic","Yu Gothic UI",sans-serif;background:var(--bg);color:var(--fg)}
main{max-width:900px;margin:0 auto}
.hdr{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:18px 20px;margin-bottom:18px;position:sticky;top:10px;z-index:2;box-shadow:0 6px 20px rgba(0,0,0,.08)}
.title-row{display:flex;flex-wrap:wrap;align-items:center;gap:10px;justify-content:space-between}
h1{font-size:18px;margin:0;word-break:break-word}
.badge{font-size:12px;padding:2px 8px;border-radius:999px;background:var(--hover);border:1px solid var(--line);color:var(--muted)}
.controls{display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin-top:12px}
.prog{flex:1;min-width:180px;display:flex;align-items:center;gap:10px}
.track{flex:1;height:8px;border-radius:999px;background:var(--bar);overflow:hidden}
.fill{height:100%;width:0;background:var(--accent);transition:width .18s ease}
.ctrl-btn{font:inherit;font-size:12px;padding:5px 10px;border-radius:6px;border:1px solid var(--line);background:var(--hover);color:var(--fg);cursor:pointer}
.ctrl-btn:hover{border-color:var(--accent)}
.toggle{display:inline-flex;align-items:center;gap:6px;font-size:13px;cursor:pointer;user-select:none}
section{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:14px 16px;margin-bottom:14px}
h2{font-size:14px;margin:0 0 10px;color:var(--accent)}
table{width:100%;border-collapse:collapse}
th,td{padding:8px 8px;border-bottom:1px solid var(--line);text-align:left;vertical-align:middle}
th{font-size:12px;color:var(--muted);font-weight:600}
tr:last-child td{border-bottom:none}
tbody tr:hover{background:var(--hover)}
.col-chk{width:36px;text-align:center}
.col-num{width:84px;text-align:right;font-variant-numeric:tabular-nums}
.chk{width:17px;height:17px;accent-color:var(--accent);cursor:pointer}
.item-btn{font:inherit;color:inherit;background:none;border:none;padding:0;margin:0;text-align:left;cursor:pointer}
.item-btn:hover{color:var(--accent);text-decoration:underline}
tr.done .item-btn,tr.done .stain,tr.done .col-num{color:var(--done);text-decoration:line-through}
body.hide-done tr.done{display:none}
.toast{position:fixed;right:20px;bottom:20px;background:var(--card);border:1px solid var(--accent);border-radius:8px;padding:8px 14px;box-shadow:0 8px 24px rgba(0,0,0,.22);opacity:0;pointer-events:none;transition:opacity .15s ease}
.toast.show{opacity:1}
@media print{.hdr{position:static;box-shadow:none}.controls .ctrl-btn,.controls .toggle,.toast{display:none}body{background:#fff;color:#000}section{break-inside:avoid}}
"#;

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn write_item_stain_section(
    out: &mut String,
    title: &str,
    headers: (&str, &str, &str, &str),
    copy_tip: &str,
    rows: &[SortedItemStainRow],
) {
    if rows.is_empty() {
        return;
    }
    let tip = escape_html(copy_tip);
    let _ = writeln!(
        out,
        "<section><h2>{}</h2><table><thead><tr>\
         <th class=\"col-chk\"></th><th>{}</th><th>{}</th>\
         <th class=\"col-num\">{}</th><th class=\"col-num\">{}</th>\
         </tr></thead><tbody>",
        escape_html(title),
        escape_html(headers.0),
        escape_html(headers.1),
        escape_html(headers.2),
        escape_html(headers.3),
    );
    for row in rows {
        let name = escape_html(&row.name);
        let stain = row
            .stain
            .as_deref()
            .map_or_else(|| "-".to_owned(), escape_html);
        let id_cell = if row.item_id == 0 {
            "-".to_owned()
        } else {
            row.item_id.to_string()
        };
        let _ = writeln!(
            out,
            "<tr data-key=\"{}\"><td class=\"col-chk\"><input type=\"checkbox\" class=\"chk\"></td>\
             <td><button type=\"button\" class=\"item-btn\" data-copy=\"{name}\" title=\"{tip}\">{name}</button></td>\
             <td class=\"stain\">{stain}</td><td class=\"col-num\">{}</td><td class=\"col-num\">{id_cell}</td></tr>",
            escape_html(&row.key),
            row.count
        );
    }
    out.push_str("</tbody></table></section>\n");
}

fn write_material_section(
    out: &mut String,
    title: &str,
    headers: (&str, &str, &str),
    copy_tip: &str,
    rows: &[SortedMaterialRow],
) {
    if rows.is_empty() {
        return;
    }
    let tip = escape_html(copy_tip);
    let _ = writeln!(
        out,
        "<section><h2>{}</h2><table><thead><tr>\
         <th class=\"col-chk\"></th><th>{}</th>\
         <th class=\"col-num\">{}</th><th class=\"col-num\">{}</th>\
         </tr></thead><tbody>",
        escape_html(title),
        escape_html(headers.0),
        escape_html(headers.1),
        escape_html(headers.2),
    );
    for row in rows {
        let name = escape_html(&row.name);
        let id_cell = if row.item_id == 0 {
            "-".to_owned()
        } else {
            row.item_id.to_string()
        };
        let _ = writeln!(
            out,
            "<tr data-key=\"{}\"><td class=\"col-chk\"><input type=\"checkbox\" class=\"chk\"></td>\
             <td><button type=\"button\" class=\"item-btn\" data-copy=\"{name}\" title=\"{tip}\">{name}</button></td>\
             <td class=\"col-num\">{}</td><td class=\"col-num\">{id_cell}</td></tr>",
            escape_html(&row.key),
            row.count
        );
    }
    out.push_str("</tbody></table></section>\n");
}

fn write_dye_section(
    out: &mut String,
    title: &str,
    headers: (&str, &str),
    copy_tip: &str,
    rows: &[SortedDyeRow],
) {
    if rows.is_empty() {
        return;
    }
    let tip = escape_html(copy_tip);
    let _ = writeln!(
        out,
        "<section><h2>{}</h2><table><thead><tr>\
         <th class=\"col-chk\"></th><th>{}</th><th class=\"col-num\">{}</th>\
         </tr></thead><tbody>",
        escape_html(title),
        escape_html(headers.0),
        escape_html(headers.1),
    );
    for row in rows {
        let name = escape_html(&row.name);
        let _ = writeln!(
            out,
            "<tr data-key=\"{}\"><td class=\"col-chk\"><input type=\"checkbox\" class=\"chk\"></td>\
             <td><button type=\"button\" class=\"item-btn\" data-copy=\"{name}\" title=\"{tip}\">{name}</button></td>\
             <td class=\"col-num\">{}</td></tr>",
            escape_html(&row.key),
            row.count
        );
    }
    out.push_str("</tbody></table></section>\n");
}

fn write_checklist_script(out: &mut String, storage_key: &str, copied_label: &str) {
    let key_json = serde_json::to_string(storage_key).unwrap_or_else(|_| "\"default\"".to_owned());
    let copied_json =
        serde_json::to_string(copied_label).unwrap_or_else(|_| "\"Copied\"".to_owned());
    let _ = writeln!(
        out,
        "<script>(function(){{\
        var K={key_json},COPIED={copied_json};\
        var rows=Array.prototype.slice.call(document.querySelectorAll('tr[data-key]'));\
        var hideEl=document.getElementById('hideDone'),resetEl=document.getElementById('resetBtn');\
        var fillEl=document.getElementById('progFill'),txtEl=document.getElementById('progText'),toast=document.getElementById('toast');\
        var state={{checked:{{}},hideDone:false}},timer=null;\
        try{{var raw=localStorage.getItem(K);if(raw){{var p=JSON.parse(raw);if(p&&typeof p==='object'){{if(p.checked&&typeof p.checked==='object')state.checked=p.checked;state.hideDone=!!p.hideDone;}}}}}}catch(_){{}}\
        function save(){{try{{localStorage.setItem(K,JSON.stringify(state));}}catch(_){{}}}}\
        function sync(){{var done=0;rows.forEach(function(r){{var c=!!state.checked[r.getAttribute('data-key')];var cb=r.querySelector('.chk');if(cb)cb.checked=c;r.classList.toggle('done',c);if(c)done++;}});document.body.classList.toggle('hide-done',state.hideDone);if(hideEl)hideEl.checked=state.hideDone;var total=rows.length;if(txtEl)txtEl.textContent=done+' / '+total;if(fillEl)fillEl.style.width=(total?(done*100/total):0).toFixed(1)+'%';}}\
        rows.forEach(function(r){{var cb=r.querySelector('.chk');if(!cb)return;cb.addEventListener('change',function(){{var k=r.getAttribute('data-key');if(cb.checked)state.checked[k]=1;else delete state.checked[k];save();sync();}});}});
        if(hideEl)hideEl.addEventListener('change',function(){{state.hideDone=!!hideEl.checked;save();sync();}});\
        if(resetEl)resetEl.addEventListener('click',function(){{state.checked={{}};save();sync();}});\
        function showToast(m){{if(!toast)return;toast.textContent=m;toast.classList.add('show');if(timer)clearTimeout(timer);timer=setTimeout(function(){{toast.classList.remove('show');}},1400);}}\
        function fallbackCopy(t){{var ta=document.createElement('textarea');ta.value=t;ta.style.position='fixed';ta.style.opacity='0';document.body.appendChild(ta);ta.select();try{{document.execCommand('copy');showToast(COPIED+': '+t);}}catch(_){{}}document.body.removeChild(ta);}}\
        document.querySelectorAll('[data-copy]').forEach(function(b){{b.addEventListener('click',function(){{var t=b.getAttribute('data-copy')||'';if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(t).then(function(){{showToast(COPIED+': '+t);}},function(){{fallbackCopy(t);}});else fallbackCopy(t);}});}});\
        sync();\
        }})();</script>"
    );
}

pub fn export_shopping_html_checklist(
    list: &ShoppingList,
    resolve_item: impl Fn(ShoppingItemKind, u16, u32) -> String,
    resolve_stain: impl Fn(u8) -> String,
) -> String {
    export_shopping_html_checklist_for_lang(list, UiLanguage::En, resolve_item, resolve_stain)
}

pub fn export_shopping_html_checklist_for_lang(
    list: &ShoppingList,
    lang: UiLanguage,
    resolve_item: impl Fn(ShoppingItemKind, u16, u32) -> String,
    resolve_stain: impl Fn(u8) -> String,
) -> String {
    let scope = scope_label(lang, list.scope);
    let title = lang.t("interchange.shopping_title");
    let page_title = format!("{} — {title} ({scope})", list.preset_name);
    let furniture_rows = sorted_item_stain_rows(
        list,
        ShoppingItemKind::Furniture,
        true,
        &resolve_item,
        &resolve_stain,
    );
    let fixture_rows = sorted_item_stain_rows(
        list,
        ShoppingItemKind::Fixture,
        false,
        &resolve_item,
        &resolve_stain,
    );
    let material_rows = sorted_material_rows(list, &resolve_item);
    let dye_rows = sorted_dye_rows(list, &resolve_stain);

    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{}</title><style>{HTML_STYLE}</style></head><body><main>\
         <header class=\"hdr\"><div class=\"title-row\"><h1>{}</h1>\
         <span class=\"badge\">{} · {}</span></div>\
         <div class=\"controls\">\
         <div class=\"prog\"><span>{}</span><div class=\"track\"><div id=\"progFill\" class=\"fill\"></div></div>\
         <strong id=\"progText\">0 / 0</strong></div>\
         <label class=\"toggle\"><input type=\"checkbox\" id=\"hideDone\"><span>{}</span></label>\
         <button type=\"button\" class=\"ctrl-btn\" id=\"resetBtn\">{}</button>\
         </div></header>",
        escape_html(lang.code()),
        escape_html(&page_title),
        escape_html(&list.preset_name),
        escape_html(title),
        escape_html(scope),
        escape_html(lang.t("interchange.shopping_html_progress")),
        escape_html(lang.t("interchange.shopping_html_hide_done")),
        escape_html(lang.t("interchange.shopping_html_reset")),
    );

    if furniture_rows.is_empty()
        && fixture_rows.is_empty()
        && material_rows.is_empty()
        && dye_rows.is_empty()
    {
        let _ = writeln!(
            out,
            "<section><p>{}</p></section>",
            escape_html(lang.t("interchange.shopping_empty"))
        );
    } else {
        let col_item = lang.t("interchange.shopping_col_item");
        let col_stain = lang.t("interchange.shopping_col_stain");
        let col_qty = lang.t("interchange.shopping_col_qty");
        let col_id = lang.t("interchange.shopping_col_item_id");
        let col_dye = lang.t("interchange.shopping_col_dye");
        let copy_tip = lang.t("interchange.shopping_html_copy_tip");

        write_item_stain_section(
            &mut out,
            lang.t("interchange.shopping_section_furniture"),
            (col_item, col_stain, col_qty, col_id),
            copy_tip,
            &furniture_rows,
        );
        write_item_stain_section(
            &mut out,
            lang.t("interchange.shopping_section_fixtures"),
            (col_item, col_stain, col_qty, col_id),
            copy_tip,
            &fixture_rows,
        );
        write_material_section(
            &mut out,
            lang.t("interchange.shopping_section_materials"),
            (col_item, col_qty, col_id),
            copy_tip,
            &material_rows,
        );
        write_dye_section(
            &mut out,
            lang.t("interchange.shopping_section_dyes"),
            (col_dye, col_qty),
            copy_tip,
            &dye_rows,
        );
    }

    out.push_str("<div id=\"toast\" class=\"toast\"></div></main>\n");
    let scope_slug = match list.scope {
        ZoneScope::Interior => "interior",
        ZoneScope::Exterior => "exterior",
    };
    let storage_key = format!("mirage-prism-shopping:{}:{scope_slug}", list.preset_id);
    write_checklist_script(
        &mut out,
        &storage_key,
        lang.t("interchange.shopping_html_copied"),
    );
    out.push_str("</body></html>\n");
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::catalog::types::PlacementCategory;
    use crate::editor::shopping::ShoppingItemRow;

    #[test]
    fn html_checklist_escapes_html_namespaces_storage_and_preserves_sort_order() {
        let mut stains = BTreeMap::new();
        stains.insert(5, 2);
        let list = ShoppingList {
            preset_id: "cafe-build".to_owned(),
            preset_name: "Cafe <script>\"Test\"</script>".to_owned(),
            scope: ZoneScope::Interior,
            items: vec![
                ShoppingItemRow {
                    kind: ShoppingItemKind::Furniture,
                    category: Some(PlacementCategory::Rug),
                    catalog_id: 2,
                    item_id: 200,
                    stain: 0,
                    count: 1,
                },
                ShoppingItemRow {
                    kind: ShoppingItemKind::Furniture,
                    category: Some(PlacementCategory::Floor),
                    catalog_id: 1,
                    item_id: 15148,
                    stain: 5,
                    count: 3,
                },
            ],
            stains,
        };
        let html = export_shopping_html_checklist_for_lang(
            &list,
            UiLanguage::Ko,
            |_, cat, _| match cat {
                1 => "글레이드 칸막이벽".to_owned(),
                _ => "아마우로트 러그".to_owned(),
            },
            |_| "스노우 화이트".to_owned(),
        );
        assert!(html.starts_with("<!DOCTYPE html><html lang=\"ko\">"));
        assert!(!html.contains("<script>\"Test\"</script>"));
        assert!(html.contains("Cafe &lt;script&gt;&quot;Test&quot;&lt;/script&gt;"));
        assert!(html.contains("mirage-prism-shopping:cafe-build:interior"));
        assert!(html.contains("data-key=\"f:1:15148:5\""));
        assert!(html.contains("data-key=\"d:5\""));
        assert!(html.find("글레이드 칸막이벽").unwrap() < html.find("아마우로트 러그").unwrap());
    }
}

//! The pattern templates of the Insert menus.

use dreist_formats::Node;

/// [re:8a256e]: the `.patterntemplate`
/// files of `<Resources>/Pattern Templates` as (name, steps on/off).
pub fn pattern_templates(resources: &std::path::Path) -> Vec<(String, Vec<bool>)> {
    let dir = resources.parent().unwrap_or(resources).join("Pattern Templates");
    let mut files: Vec<std::path::PathBuf> =
        std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("patterntemplate"))).collect()).unwrap_or_default();
    files.sort();
    files
        .iter()
        .filter_map(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            let root = Node::parse(&text).ok()?;
            let n = if root.class == "InsertablePattern" { root } else { root.children.into_iter().find(|c| c.class == "InsertablePattern")? };
            let bits: Vec<bool> = (0..).map_while(|i| n.attr(&format!("Element{i}")).map(|v| v.trim() == "true")).collect();
            if bits.is_empty() {
                return None;
            }
            // `<VString name="PatternName">text</VString>` (text content).
            let name = text
                .split_once("name=\"PatternName\">")
                .and_then(|(_, r)| r.split_once('<'))
                .map(|(t, _)| t.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            Some((name, bits))
        })
        .collect()
}

/// The Insert menus' items: each template as a picture of its steps, in
/// file order ([re:7b2e94]).
pub fn insert_items(templates: &[(String, Vec<bool>)]) -> Vec<String> {
    templates.iter().map(|(_, bits)| dreist_gui::menu::pattern_item(bits)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_read_in_file_order_and_show_as_pictures() {
        let root = std::env::temp_dir().join(format!("dreist-templates-{}", std::process::id()));
        let dir = root.join("Pattern Templates");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, label: &str, bits: &[bool]| {
            let bits: String = bits.iter().enumerate().map(|(i, b)| format!(" Element{i}=\"{b}\"")).collect();
            let text = format!("<InsertablePattern PatternVersion=\"2\"{bits}><VString name=\"PatternName\">{label}</VString></InsertablePattern>");
            std::fs::write(dir.join(name), text).unwrap();
        };
        file("b.patterntemplate", "Second", &[false, true]);
        file("a.patterntemplate", "First", &[true, false, true]);
        std::fs::write(dir.join("c.patterntemplate"), "damaged").unwrap();
        std::fs::write(dir.join("notes.txt"), "no template").unwrap();
        let t = pattern_templates(&root.join("Skin"));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(t, [("First".to_string(), vec![true, false, true]), ("Second".to_string(), vec![false, true])]);
        let shown: Vec<_> = insert_items(&t).iter().map(|i| dreist_gui::menu::pattern_steps(i)).collect();
        assert_eq!(shown, [Some(vec![true, false, true]), Some(vec![false, true])]);
    }
}

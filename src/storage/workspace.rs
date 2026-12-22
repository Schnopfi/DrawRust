use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Document, PageLayout};
use crate::storage::io::save_atomic;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageEntry {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionEntry {
    pub name: String,
    pub path: PathBuf,
    pub pages: Vec<PageEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookEntry {
    pub name: String,
    pub path: PathBuf,
    pub sections: Vec<SectionEntry>,
}

#[derive(Debug)]
pub struct Workspace {
    root: PathBuf,
    notebooks: Vec<NotebookEntry>,
}

impl Workspace {
    /// Opens an existing notebook directory or creates it.
    /// If the directory contains no notebooks, bootstraps `Standard/Notizen/Willkommen.draw`.
    pub fn open_or_init(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&root)
            .map_err(|e| format!("Notizbuch-Ordner konnte nicht erstellt werden: {e}"))?;

        let mut ws = Self {
            root,
            notebooks: Vec::new(),
        };
        ws.refresh()?;

        if ws.notebooks.is_empty() {
            let welcome = ws
                .root
                .join("Standard")
                .join("Notizen")
                .join("Willkommen.draw");
            save_atomic(&welcome, &Document::new())?;
            ws.refresh()?;
        }

        Ok(ws)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn notebooks(&self) -> &[NotebookEntry] {
        &self.notebooks
    }

    pub fn first_page(&self) -> Option<PathBuf> {
        for nb in &self.notebooks {
            for sec in &nb.sections {
                if let Some(page) = sec.pages.first() {
                    return Some(page.path.clone());
                }
            }
        }
        None
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        let mut notebooks = Vec::new();
        let entries = fs::read_dir(&self.root)
            .map_err(|e| format!("Notizbuch-Ordner konnte nicht gelesen werden: {e}"))?;

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = visible_file_name(&path) else {
                continue;
            };
            let sections = scan_sections(&path)?;
            notebooks.push(NotebookEntry {
                name,
                path,
                sections,
            });
        }

        notebooks.sort_by_key(|n| n.name.to_lowercase());
        self.notebooks = notebooks;
        Ok(())
    }

    pub fn sanitize_name(raw: &str) -> Result<String, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Name darf nicht leer sein.".to_string());
        }
        if trimmed == "." || trimmed == ".." {
            return Err("Ungültiger Name.".to_string());
        }
        if trimmed.starts_with('.') {
            return Err("Name darf nicht mit '.' beginnen.".to_string());
        }
        for ch in trimmed.chars() {
            if ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
            {
                return Err(format!("Ungültiges Zeichen im Namen: '{ch}'"));
            }
        }
        Ok(trimmed.to_string())
    }

    pub fn create_notebook(&mut self, name: &str) -> Result<PathBuf, String> {
        let clean = Self::sanitize_name(name)?;
        let path = self.root.join(clean);
        if path.exists() {
            return Err("Notizbuch existiert bereits.".to_string());
        }
        fs::create_dir(&path)
            .map_err(|e| format!("Notizbuch konnte nicht erstellt werden: {e}"))?;
        self.refresh()?;
        Ok(path)
    }

    pub fn rename_notebook(&mut self, path: &Path, new_name: &str) -> Result<PathBuf, String> {
        self.ensure_inside_root(path)?;
        let clean = Self::sanitize_name(new_name)?;
        let target = self.root.join(clean);
        if target == path {
            return Ok(target);
        }
        if target.exists() {
            return Err("Ein Notizbuch mit diesem Namen existiert bereits.".to_string());
        }
        fs::rename(path, &target)
            .map_err(|e| format!("Notizbuch konnte nicht umbenannt werden: {e}"))?;
        self.refresh()?;
        Ok(target)
    }

    pub fn delete_notebook(&mut self, path: &Path) -> Result<(), String> {
        self.ensure_inside_root(path)?;
        fs::remove_dir_all(path)
            .map_err(|e| format!("Notizbuch konnte nicht gelöscht werden: {e}"))?;
        self.refresh()
    }

    pub fn create_section(&mut self, notebook: &Path, name: &str) -> Result<PathBuf, String> {
        self.ensure_inside_root(notebook)?;
        let clean = Self::sanitize_name(name)?;
        let path = notebook.join(clean);
        if path.exists() {
            return Err("Abschnitt existiert bereits.".to_string());
        }
        fs::create_dir(&path)
            .map_err(|e| format!("Abschnitt konnte nicht erstellt werden: {e}"))?;
        self.refresh()?;
        Ok(path)
    }

    pub fn rename_section(&mut self, path: &Path, new_name: &str) -> Result<PathBuf, String> {
        self.ensure_inside_root(path)?;
        let parent = path
            .parent()
            .ok_or_else(|| "Ungültiger Abschnittspfad.".to_string())?;
        self.ensure_inside_root(parent)?;
        let clean = Self::sanitize_name(new_name)?;
        let target = parent.join(clean);
        if target == path {
            return Ok(target);
        }
        if target.exists() {
            return Err("Ein Abschnitt mit diesem Namen existiert bereits.".to_string());
        }
        fs::rename(path, &target)
            .map_err(|e| format!("Abschnitt konnte nicht umbenannt werden: {e}"))?;
        self.refresh()?;
        Ok(target)
    }

    pub fn delete_section(&mut self, path: &Path) -> Result<(), String> {
        self.ensure_inside_root(path)?;
        fs::remove_dir_all(path)
            .map_err(|e| format!("Abschnitt konnte nicht gelöscht werden: {e}"))?;
        self.refresh()
    }

    #[cfg(test)]
    pub fn create_page(&mut self, section: &Path, name: &str) -> Result<PathBuf, String> {
        self.create_page_with_layout(section, name, PageLayout::default())
    }

    pub fn create_page_with_layout(
        &mut self,
        section: &Path,
        name: &str,
        layout: PageLayout,
    ) -> Result<PathBuf, String> {
        self.ensure_inside_root(section)?;
        let clean = strip_draw_suffix(&Self::sanitize_name(name)?);
        let clean = Self::sanitize_name(&clean)?;
        let path = section.join(format!("{clean}.draw"));
        if path.exists() {
            return Err("Seite existiert bereits.".to_string());
        }
        let doc = Document {
            layout,
            ..Document::new()
        };
        save_atomic(&path, &doc)?;
        self.refresh()?;
        Ok(path)
    }

    pub fn rename_page(&mut self, path: &Path, new_name: &str) -> Result<PathBuf, String> {
        self.ensure_inside_root(path)?;
        let parent = path
            .parent()
            .ok_or_else(|| "Ungültiger Seitenpfad.".to_string())?;
        self.ensure_inside_root(parent)?;
        let clean = strip_draw_suffix(&Self::sanitize_name(new_name)?);
        let clean = Self::sanitize_name(&clean)?;
        let target = parent.join(format!("{clean}.draw"));
        if target == path {
            return Ok(target);
        }
        if target.exists() {
            return Err("Eine Seite mit diesem Namen existiert bereits.".to_string());
        }
        fs::rename(path, &target)
            .map_err(|e| format!("Seite konnte nicht umbenannt werden: {e}"))?;
        self.refresh()?;
        Ok(target)
    }

    pub fn delete_page(&mut self, path: &Path) -> Result<(), String> {
        self.ensure_inside_root(path)?;
        fs::remove_file(path).map_err(|e| format!("Seite konnte nicht gelöscht werden: {e}"))?;
        self.refresh()
    }

    fn ensure_inside_root(&self, path: &Path) -> Result<(), String> {
        if path == self.root {
            return Ok(());
        }
        let root_canon =
            fs::canonicalize(&self.root).map_err(|e| format!("Root-Pfad ungültig: {e}"))?;
        let target_canon =
            fs::canonicalize(path).map_err(|e| format!("Ziel-Pfad ungültig: {e}"))?;
        if !target_canon.starts_with(&root_canon) {
            return Err("Pfad liegt außerhalb des Notizbuch-Ordners.".to_string());
        }
        Ok(())
    }
}

fn strip_draw_suffix(name: &str) -> String {
    if let Some(stripped) = name.strip_suffix(".draw") {
        stripped.to_string()
    } else {
        name.to_string()
    }
}

fn visible_file_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if name.starts_with('.') {
        return None;
    }
    Some(name.to_string())
}

fn scan_sections(notebook_path: &Path) -> Result<Vec<SectionEntry>, String> {
    let mut sections = Vec::new();
    let entries = fs::read_dir(notebook_path)
        .map_err(|e| format!("Abschnitte konnten nicht gelesen werden: {e}"))?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = visible_file_name(&path) else {
            continue;
        };
        let pages = scan_pages(&path)?;
        sections.push(SectionEntry { name, path, pages });
    }

    sections.sort_by_key(|s| s.name.to_lowercase());
    Ok(sections)
}

fn scan_pages(section_path: &Path) -> Result<Vec<PageEntry>, String> {
    let mut pages = Vec::new();
    let entries = fs::read_dir(section_path)
        .map_err(|e| format!("Seiten konnten nicht gelesen werden: {e}"))?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = visible_file_name(&path) else {
            continue;
        };
        if file_name.ends_with(".tmp") {
            continue;
        }
        let Some(stem) = file_name.strip_suffix(".draw") else {
            continue;
        };
        pages.push(PageEntry {
            name: stem.to_string(),
            path,
        });
    }

    pages.sort_by_key(|p| p.name.to_lowercase());
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("drawrust_ws_test_{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn bootstrap_creates_default_hierarchy() {
        let root = temp_dir();
        let ws = Workspace::open_or_init(root.clone()).expect("open_or_init should succeed");
        assert_eq!(ws.notebooks().len(), 1);
        assert_eq!(ws.notebooks()[0].name, "Standard");
        assert_eq!(ws.notebooks()[0].sections[0].name, "Notizen");
        assert_eq!(ws.notebooks()[0].sections[0].pages[0].name, "Willkommen");
        assert!(ws.first_page().is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn crud_notebook_section_page() {
        let root = temp_dir();
        let mut ws = Workspace::open_or_init(root.clone()).expect("open");

        let nb = ws.create_notebook("Mathe").expect("create nb");
        let nb = ws.rename_notebook(&nb, "Analysis").expect("rename nb");
        let sec = ws.create_section(&nb, "Vorlesung").expect("create sec");
        let sec = ws.rename_section(&sec, "VL").expect("rename sec");
        let page = ws.create_page(&sec, "Woche1").expect("create page");
        let page = ws
            .rename_page(&page, "Woche1_Neu.draw")
            .expect("rename page");
        assert!(page.exists());
        assert_eq!(page.file_name().unwrap(), "Woche1_Neu.draw");

        ws.delete_page(&page).expect("delete page");
        assert!(!page.exists());
        ws.delete_section(&sec).expect("delete sec");
        assert!(!sec.exists());
        ws.delete_notebook(&nb).expect("delete nb");
        assert!(!nb.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ignores_hidden_and_tmp_entries() {
        let root = temp_dir();
        let mut ws = Workspace::open_or_init(root.clone()).expect("open");

        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join(".stfolder")).unwrap();
        let sec = ws.notebooks()[0].sections[0].path.clone();
        fs::write(sec.join("temp.draw.tmp"), b"{}").unwrap();
        fs::write(sec.join(".hidden.draw"), b"{}").unwrap();
        fs::write(sec.join("readme.txt"), b"hi").unwrap();

        ws.refresh().expect("refresh");
        assert_eq!(ws.notebooks().len(), 1);
        assert_eq!(ws.notebooks()[0].sections[0].pages.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_name_rejects_invalid() {
        assert!(Workspace::sanitize_name("").is_err());
        assert!(Workspace::sanitize_name("   ").is_err());
        assert!(Workspace::sanitize_name(".").is_err());
        assert!(Workspace::sanitize_name("..").is_err());
        assert!(Workspace::sanitize_name(".hidden").is_err());
        assert!(Workspace::sanitize_name("a/b").is_err());
        assert!(Workspace::sanitize_name("a\\b").is_err());
        assert!(Workspace::sanitize_name("a:b").is_err());
        assert!(Workspace::sanitize_name("a*b").is_err());
        assert_eq!(
            Workspace::sanitize_name("  Kapitel 1  ").unwrap(),
            "Kapitel 1"
        );
    }
}

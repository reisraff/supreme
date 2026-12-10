use std::fs;
use std::path::{Path, PathBuf};

/// Names never shown in the folder tree.
const HIDDEN: &[&str] = &[".git"];

/// A folder tree node. Directory children are read lazily, on first expand.
pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub children: Option<Vec<Node>>,
}

impl Node {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            is_dir: path.is_dir(),
            children: None,
        }
    }

    /// The node for `path`, if it is this one or a loaded descendant.
    pub fn find_mut(&mut self, path: &Path) -> Option<&mut Node> {
        if self.path == path {
            return Some(self);
        }
        if !path.starts_with(&self.path) {
            return None;
        }
        self.children.as_mut()?.iter_mut().find_map(|c| c.find_mut(path))
    }

    /// Forgets the children so they are read again when next shown.
    pub fn reload(&mut self) {
        self.is_dir = self.path.is_dir();
        self.children = None;
    }

    pub fn children(&mut self) -> &mut Vec<Node> {
        let path = &self.path;
        self.children.get_or_insert_with(|| read_children(path))
    }
}

pub fn read_children(dir: &Path) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes: Vec<Node> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !HIDDEN.contains(&name.as_ref()) && !crate::fileio::is_temp_name(&name)
        })
        .map(|e| Node::new(&e.path()))
        .collect();
    nodes.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs_first_case_insensitive_hides_git() {
        let dir = std::env::temp_dir().join(format!("supreme-tree-{}", std::process::id()));
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("b.txt"), "").unwrap();
        fs::write(dir.join("A.txt"), "").unwrap();
        fs::write(dir.join("src/main.rs"), "").unwrap();

        let mut root = Node::new(&dir);
        let names: Vec<_> = root.children().iter().map(|n| n.name.clone()).collect();
        assert_eq!(names, ["src", "A.txt", "b.txt"]);
        assert_eq!(root.children()[0].children()[0].name, "main.rs");
        fs::write(dir.join("src/lib.rs"), "").unwrap();
        root.find_mut(&dir.join("src")).unwrap().reload();
        assert_eq!(root.children()[0].children().len(), 2, "reload reads the folder again");
        assert!(root.find_mut(&dir.join("nope")).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}

use std::path::Path;

// Check the requested spelling before resolving any filesystem entries.
pub(crate) fn is_local_directory_path(path: &Path) -> bool {
    let location = path.to_string_lossy();
    if location.starts_with("//") || location.contains("://") {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};

        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            return match prefix.kind() {
                // Canonicalizing a local Windows path can add the verbatim disk prefix.
                Prefix::VerbatimDisk(_) => {
                    components.next() == Some(Component::RootDir)
                        && path
                            .as_os_str()
                            .as_encoded_bytes()
                            .get(prefix.as_os_str().len())
                            == Some(&b'\\')
                }
                Prefix::Disk(_) => true,
                _ => false,
            };
        }
        if location.starts_with(r"\/") || location.starts_with(r"/\") {
            return false;
        }
    }
    !location.starts_with("\\\\")
}

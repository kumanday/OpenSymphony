// Only material reviewed for publication in the public docs tree can
// supply prose. The graph supplies verified references, never private text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicTopics {
    repository: String,
    topics: BTreeMap<String, PublicTopic>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicTopic {
    decision: String,
    check: String,
    caution: String,
    source: PathBuf,
}

impl PublicTopics {
    fn load(config: &MemoryConfig) -> Result<Option<Self>, MemoryError> {
        let path = config.docs.public_root.join("memory-topics.yaml");
        if !path.try_exists().map_err(graph_error)? {
            return Ok(None);
        }
        ensure_repo_contained(&config.repo_root, &path)?;
        if path.is_symlink() {
            return Err(graph_error("symlink public topics file"));
        }
        let bytes = read_to_string(&path)?;
        let guide: Self = serde_yaml::from_str(&bytes)
            .map_err(|source| MemoryError::ParseYaml { path, source })?;
        if github_slug(&guide.repository)? != guide.repository {
            return Err(graph_error("expected OWNER/REPO in public topics"));
        }
        Ok(Some(guide))
    }

    fn section(
        &self,
        config: &MemoryConfig,
        area: &AreaConfig,
        captures: &[StoredCapture],
    ) -> Result<Option<String>, MemoryError> {
        let Some(topic) = self.topics.get(&area.slug) else {
            return Ok(None);
        };
        let path = &topic.source;
        let source = path
            .to_str()
            .ok_or_else(|| graph_error("non-UTF8 topic reference"))?;
        let target = config.repo_root.join(path);
        ensure_repo_contained(&config.repo_root, &target)?;
        if !target.is_file()
            || !source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-./".contains(&c))
            || path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || source.starts_with(".opensymphony/")
            || source.starts_with(".git/")
        {
            return Err(graph_error(format!(
                "invalid source for public topic {}",
                area.slug
            )));
        }
        for field in [&topic.decision, &topic.check, &topic.caution] {
            if field.trim().is_empty()
                || field.contains(['\r', '\n', '<', '>'])
                || contains_private_memory_link(field)
                || contains_private_value(&field.to_ascii_lowercase())
            {
                return Err(graph_error(format!(
                    "unsafe or empty guidance for {}",
                    area.slug
                )));
            }
        }
        let parent = area
            .docs_target
            .parent()
            .and_then(|p| p.strip_prefix(&config.repo_root).ok())
            .ok_or_else(|| graph_error("invalid docs directory"))?;
        let up = "../".repeat(parent.components().count());
        let mut out = format!(
            "## Implementation notes\n\n{}\n\n**Verification.** {}\n\n**Failure mode.** {}\n\n[`{source}`]({up}{source})",
            topic.decision, topic.check, topic.caution
        );
        let mut prs = BTreeSet::new();
        for capture in captures {
            for pr in &capture.prs {
                let url = format!("https://github.com/{}/pull/{}", self.repository, pr.number);
                if pr.number > 0
                    && pr
                        .url
                        .as_deref()
                        .is_some_and(|v| v.eq_ignore_ascii_case(&url))
                    && pr.merge_sha.as_ref().is_some_and(|s| {
                        matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    && pr.changed_files.iter().any(|f| f.path == *path)
                {
                    prs.insert(pr.number);
                }
            }
        }
        for number in prs.iter().rev().take(3) {
            out.push_str(&format!(
                " · [PR #{number}](https://github.com/{}/pull/{number})",
                self.repository
            ));
        }
        out.push_str("\n\n");
        Ok(Some(out))
    }
}

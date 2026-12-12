// Native LadybugDB ownership, schema and transactions. SQL is never accepted here.
use lbug::{Database, SystemConfig, Value as Param};
use std::sync::{Arc, Weak};

struct GraphStore {
    db: Database,
    writer: Mutex<()>,
    views: ViewCache,
    epoch: AtomicU64,
    read_only: bool,
}
type Session<'a> = lbug::Connection<'a>;
type Bindings<'a> = Vec<(&'a str, Param)>;
type GraphRows = Vec<Vec<Param>>;
#[derive(Clone)]
pub struct GraphHandle(Arc<GraphStore>, bool);
type Connection = GraphHandle;
static GRAPHS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<GraphStore>>>> = OnceLock::new();
const GRAPH_SCHEMA: &str = include_str!("schema.cypher");
fn graph_error(e: impl fmt::Display) -> MemoryError {
    MemoryError::InvalidInput(format!("LadybugDB: {e}"))
}
fn param(s: impl ToString) -> Param {
    Param::String(s.to_string())
}
fn string_col(v: &Param) -> Result<&str, MemoryError> {
    if let Param::String(s) = v {
        Ok(s)
    } else {
        Err(graph_error("missing string column"))
    }
}
fn run_query(c: &Session<'_>, q: &str, args: Bindings<'_>) -> Result<GraphRows, MemoryError> {
    let mut plan = c.prepare(q).map_err(graph_error)?;
    let rows = c.execute(&mut plan, args).map_err(graph_error)?;
    rows.map(|row| row.map_err(graph_error)).collect()
}
fn statement(c: &Session<'_>, q: &str) -> Result<(), MemoryError> {
    c.query(q).map_err(graph_error)?;
    Ok(())
}
fn decode_rows<T: serde::de::DeserializeOwned>(rows: GraphRows) -> Result<Vec<T>, MemoryError> {
    rows.into_iter()
        .map(|r| Ok(serde_json::from_str(string_col(&r[0])?)?))
        .collect()
}
fn transaction<T>(
    c: &Session<'_>,
    f: impl FnOnce(&Session<'_>) -> Result<T, MemoryError>,
) -> Result<T, MemoryError> {
    statement(c, "BEGIN TRANSACTION")?;
    let result = f(c).and_then(|value| {
        statement(
            c,
            "MATCH (m:GraphMeta {id:'instance'}) SET m.generation=m.generation+1",
        )?;
        statement(c, "COMMIT")?;
        Ok(value)
    });
    if result.is_err() {
        let _ = c.query("ROLLBACK");
    }
    result
}
impl GraphHandle {
    fn session(&self) -> Result<Session<'_>, MemoryError> {
        Session::new(&self.0.db).map_err(graph_error)
    }
    fn read(&self, q: &str, args: Bindings<'_>) -> Result<GraphRows, MemoryError> {
        run_query(&self.session()?, q, args)
    }
    fn write<T>(
        &self,
        f: impl FnOnce(&Session<'_>) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        if self.1 || self.0.read_only {
            return Err(graph_error("database is read-only"));
        }
        let _guard = self.0.writer.lock().map_err(graph_error)?;
        let value = transaction(&self.session()?, f)?;
        self.0.epoch.fetch_add(1, Ordering::Release);
        Ok(value)
    }
}
pub fn open_memory_graph(config: &MemoryConfig) -> Result<GraphHandle, MemoryError> {
    open_index(config)
}
fn open_index(config: &MemoryConfig) -> Result<Connection, MemoryError> {
    open_graph(&config.index_path, false)
}
fn open_existing_index_read_only(config: &MemoryConfig) -> Result<Option<Connection>, MemoryError> {
    if !config.index_path.try_exists().map_err(graph_error)? {
        return Ok(None);
    }
    open_graph(&config.index_path, true).map(Some)
}
fn open_graph(path: &Path, read_only: bool) -> Result<GraphHandle, MemoryError> {
    if path.extension() == Some(OsStr::new("duckdb"))
        || (path.extension() == Some(OsStr::new("lbug"))
            && !path.exists()
            && path.with_extension("duckdb").exists())
    {
        return Err(graph_error(
            "legacy catalog detected. Run the offline extractor and verify the migration before activation",
        ));
    }
    let mut registry = GRAPHS
        .get_or_init(Default::default)
        .lock()
        .map_err(graph_error)?;
    registry.retain(|_, db| db.strong_count() != 0);
    let parent = path
        .parent()
        .ok_or_else(|| graph_error("database path needs a parent"))?;
    if !read_only {
        create_dir_all(parent)?;
    }
    let path = parent.canonicalize().map_err(graph_error)?.join(
        path.file_name()
            .ok_or_else(|| graph_error("missing graph filename"))?,
    );
    if path.is_symlink() {
        return Err(graph_error("symlinked graph refused"));
    }
    if let Some(store) = registry.get(&path).and_then(Weak::upgrade) {
        if !read_only && store.read_only {
            return Err(graph_error("read-only owner is active"));
        }
        return Ok(GraphHandle(store, read_only));
    }
    let settings = SystemConfig::default()
        .read_only(read_only)
        .buffer_pool_size(128 << 20)
        .max_num_threads(2)
        .enable_multi_writes(false)
        .throw_on_wal_replay_failure(true);
    let initialized = path.metadata().is_ok_and(|m| m.len() > 0);
    let db = Database::new(&path, settings).map_err(graph_error)?;
    {
        let c = Session::new(&db).map_err(graph_error)?;
        if initialized {
            check_graph_schema(&c)?;
        }
        if !read_only {
            for ddl in GRAPH_SCHEMA
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                statement(&c, ddl)?;
            }
        }
        if !initialized {
            check_graph_schema(&c)?;
        }
    }
    let store = Arc::new(GraphStore {
        db,
        writer: Mutex::new(()),
        views: Mutex::new(lru::LruCache::new(
            std::num::NonZeroUsize::new(8).expect("positive view capacity"),
        )),
        epoch: AtomicU64::new(0),
        read_only,
    });
    registry.insert(path, Arc::downgrade(&store));
    Ok(GraphHandle(store, read_only))
}
fn keyed_id(parts: &[&str]) -> String {
    sha256_bytes_hex(&serde_json::to_vec(parts).expect("string tuple"))
}

#[cfg(test)]
pub(crate) fn inspect_capture(
    config: &MemoryConfig,
    key: &str,
) -> (Vec<KnowledgeScope>, Vec<MemorySourceRef>) {
    let issue = find_indexed_issue(config, key)
        .expect("read fixture")
        .expect("fixture record exists");
    (issue.scope_refs, issue.source_refs)
}
#[cfg(test)]
pub(crate) fn inspect_code(config: &MemoryConfig, revision: &str) -> Vec<CodeIntelDocumentInput> {
    let db = open_existing_index_read_only(config)
        .expect("open graph")
        .expect("graph exists");
    db.repos()
        .expect("graph fixture")
        .iter()
        .flat_map(|repo| {
            db.view(repo, revision)
                .expect("graph fixture")
                .files
                .values()
                .filter_map(|f| f.document.clone())
                .collect::<Vec<_>>()
        })
        .collect()
}
#[cfg(test)]
pub(crate) fn inspect_symbols(config: &MemoryConfig, revision: &str) -> Vec<CodeSymbolRecord> {
    let db = open_existing_index_read_only(config)
        .expect("open graph")
        .expect("graph exists");
    db.repos()
        .expect("graph fixture")
        .iter()
        .flat_map(|repo| {
            db.view(repo, revision)
                .expect("graph fixture")
                .symbols
                .values()
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect()
}

fn check_graph_schema(c: &Session<'_>) -> Result<(), MemoryError> {
    let row = run_query(
        c,
        "MATCH (m:GraphMeta {id:'instance'}) RETURN m.schemaVersion",
        vec![],
    )?;
    if !matches!(row.first().and_then(|r| r.first()), Some(Param::Int64(1))) {
        return Err(graph_error("unsupported graph schema"));
    }
    Ok(())
}

pub fn memory_generation(config: &MemoryConfig) -> Result<u64, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(0);
    };
    let rows = db.read(
        "MATCH (m:GraphMeta {id:'instance'}) RETURN m.generation",
        vec![],
    )?;
    match rows.first().and_then(|r| r.first()) {
        Some(Param::Int64(v)) => u64::try_from(*v).map_err(graph_error),
        _ => Err(graph_error("missing graph generation")),
    }
}

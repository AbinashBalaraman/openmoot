//! Exact ordinary OpenMoot storage profiles; never create or migrate a DB here.
use super::{Db, Result, StageError};
use rusqlite::Connection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomPackagesProfile {
    Legacy,
    Packages,
    CheckpointSources,
    PackagesAndCheckpointSources,
    Reviewed, ReviewedPackages, ReviewedSources, ReviewedPackagesAndSources,
}

impl RoomPackagesProfile {
    pub fn has_review(self)->bool { matches!(self,Self::Reviewed|Self::ReviewedPackages|Self::ReviewedSources|Self::ReviewedPackagesAndSources) }
    pub fn has_packages(self) -> bool {
        matches!(self, Self::Packages | Self::PackagesAndCheckpointSources | Self::ReviewedPackages | Self::ReviewedPackagesAndSources)
    }

    pub fn has_checkpoint_sources(self) -> bool {
        matches!(self, Self::CheckpointSources | Self::PackagesAndCheckpointSources | Self::ReviewedSources | Self::ReviewedPackagesAndSources)
    }
}

const STOCK_OBJECTS: &[(&str, &str)] = &[
    ("agenda_items", "table"),
    ("checkin_presence", "table"),
    ("checkin_runs", "table"),
    ("coordination_inbox", "table"),
    ("coordination_inbox_handoff_reviews", "table"),
    ("coordination_progress", "table"),
    ("file_revisions", "table"),
    ("files", "table"),
    ("guest_invitations", "table"),
    ("human_guests", "table"),
    ("meeting_displays", "table"),
    ("meeting_png", "table"),
    ("meeting_png_generation", "table"),
    ("meeting_runs", "table"),
    ("meeting_schedule", "table"),
    ("meeting_updates", "table"),
    ("members", "table"),
    ("messages", "table"),
    ("observer_access", "table"),
    ("reactions", "table"),
    ("requests", "table"),
    ("room_attachments", "table"),
    ("rooms", "table"),
    ("scheduled", "table"),
    ("sqlite_schema", "table"),
    ("sqlite_sequence", "table"),
    ("task_chat_sources", "table"),
    ("task_comments", "table"),
    ("task_meeting_sources", "table"),
    ("task_workflow_artifacts", "table"),
    ("task_workflow_checkpoints", "table"),
    ("task_workflow_prerequisite_proofs", "view"),
    ("task_workflow_prerequisite_states", "view"),
    ("task_workflow_prerequisites", "table"),
    ("task_workflow_review_replacements", "table"),
    ("task_workflow_reviews", "table"),
    ("task_workflows", "table"),
    ("tasks", "table"),
    ("votes", "table"),
];

const LEGACY_EXPLICIT: &[(&str, &str)] = &[
    ("coordination_inbox_recipient", "index"),
    ("coordination_inbox_sender", "index"),
    ("coordination_progress_room", "index"),
    ("coordination_progress_task", "index"),
    ("discard_closed_meeting_png", "trigger"),
    ("guest_invitations_room_expiry", "index"),
    ("idx_meeting_png_source", "index"),
    ("idx_meeting_runs", "index"),
    ("idx_meeting_sched_unique", "index"),
    ("idx_messages_conv", "index"),
    ("idx_observer_access_room", "index"),
    ("idx_room_attachments_room_id", "index"),
    ("idx_updates_run", "index"),
    ("task_workflow_close_revokes_lease", "trigger"),
    ("task_workflow_member_removal_revokes_lease", "trigger"),
    ("task_workflow_prereq_reopen_revokes_proof", "trigger"),
    ("task_workflow_prereq_source", "index"),
    ("task_workflow_review_replacements_revision", "index"),
    ("task_workflow_reviews_revision", "index"),
    ("task_workflows_room", "index"),
];

const PACKAGE_TABLE: &str = "room_packages";
const PACKAGE_INDEX: &str = "idx_room_packages_room_id";

fn catalog(conn: &Connection, sql: &str, max: usize) -> Result<Vec<(String, String)>> {
    let mut statement = conn.prepare(sql).map_err(|_| StageError::Schema)?;
    let enumerated = statement.query_map([(max+1) as i64], |r| Ok((r.get(0)?,r.get(1)?)))
        .map_err(|_| StageError::Schema)?;
    let rows = enumerated.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| StageError::Schema)?;
    if rows.len() > max { return Err(StageError::Schema); }
    Ok(rows)
}

fn compare_catalog<'a>(
    rows: Vec<(String,String)>, baseline: &[(&'a str,&'a str)],
    added: impl IntoIterator<Item=(&'a str,&'a str)>,
) -> Result<()> {
    let mut expected = baseline.to_vec();
    expected.extend(added);
    expected.sort_unstable();
    if !rows.iter().map(|(name, kind)| (name.as_str(),kind.as_str())).eq(expected) {
        return Err(StageError::Schema);
    }
    Ok(())
}

fn package_definitions(conn: &Connection, schema: &str) -> Result<Vec<(String, String, String)>> {
    // schema is either the fixed "main" or controlled "plain" alias, not user SQL.
    let sql = format!("SELECT name,type,sql FROM {schema}.sqlite_schema
                      WHERE tbl_name='room_packages' ORDER BY name LIMIT 3");
    let mut statement = conn.prepare(&sql).map_err(|_| StageError::Schema)?;
    let entries = statement.query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .map_err(|_| StageError::Schema)?;
    entries.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| StageError::Schema)
}

pub(super) fn verify_inventory(conn: &Connection, db: Db) -> Result<RoomPackagesProfile> {
    let schema = db.name();
    let reviewed=crate::review_schema::present(conn,schema).map_err(|_| StageError::Schema)?;
    let defs=if reviewed { crate::review_schema::definitions().map_err(|_| StageError::Schema)? } else {Vec::new()};
    let new_tables=defs.iter().filter(|x| x.1=="table").map(|x|(x.0.as_str(),"table"));
    let new_indexes=defs.iter().filter(|x| x.1=="index").map(|x|(x.0.as_str(),"index"));
    let tables = catalog(conn, &format!(
        "SELECT name,type FROM pragma_table_list WHERE schema='{schema}' ORDER BY name LIMIT ?1"),
        STOCK_OBJECTS.len()+2+new_tables.clone().count())?;
    let has_packages = tables.iter().any(|(name, _)| name == PACKAGE_TABLE);
    let has_sources = crate::db::verify_checkpoint_sources(conn,schema).map_err(|_| StageError::Schema)?;
    compare_catalog(tables, STOCK_OBJECTS, [
        has_packages.then_some((PACKAGE_TABLE,"table")),
        has_sources.then_some((crate::db::CHECKPOINT_SOURCE_TABLE,"table")),
    ].into_iter().flatten().chain(new_tables))?;
    let extras = catalog(conn, &format!(
        "SELECT name,type FROM {schema}.sqlite_schema
         WHERE type IN ('index','trigger') AND name NOT GLOB 'sqlite_autoindex_*'
         ORDER BY name LIMIT ?1"), LEGACY_EXPLICIT.len()+1+new_indexes.clone().count())?;
    compare_catalog(extras, LEGACY_EXPLICIT, has_packages.then_some((PACKAGE_INDEX,"index")).into_iter().chain(new_indexes))?;
    if has_packages {
        // Derive canonical SQL from fixed stock DDL in an isolated reference;
        // never execute SQL read from the subject file.
        let authority = Connection::open_in_memory().map_err(|_| StageError::Schema)?;
        authority.execute_batch(crate::room_packages::PACKAGE_SCHEMA).map_err(|_| StageError::Schema)?;
        let expected = package_definitions(&authority,"main")?;
        if expected.len()!=2 || expected[0].0!=PACKAGE_INDEX || expected[0].1!="index"
            || expected[1].0!=PACKAGE_TABLE || expected[1].1!="table"
            || package_definitions(conn,schema)? != expected {
            return Err(StageError::Schema);
        }
    }
    if reviewed { return Ok(match (has_packages,has_sources) {
        (false,false)=>RoomPackagesProfile::Reviewed,(true,false)=>RoomPackagesProfile::ReviewedPackages,
        (false,true)=>RoomPackagesProfile::ReviewedSources,(true,true)=>RoomPackagesProfile::ReviewedPackagesAndSources,
    }); }
    Ok(match (has_packages,has_sources) {
        (false,false) => RoomPackagesProfile::Legacy,
        (true,false) => RoomPackagesProfile::Packages,
        (false,true) => RoomPackagesProfile::CheckpointSources,
        (true,true) => RoomPackagesProfile::PackagesAndCheckpointSources,
    })
}

/// Read-only package activation gate for the already-open guarded database.
pub fn verify_room_packages_profile(conn: &Connection) -> Result<RoomPackagesProfile> {
    verify_inventory(conn,Db::Main)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_legacy_and_added_packages_are_distinct_and_read_only() {
        let conn=Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Ok(RoomPackagesProfile::Legacy));
        assert!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='room_packages')",[],|r|r.get::<_,bool>(0)).unwrap());
        conn.execute_batch(crate::room_packages::PACKAGE_SCHEMA).unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Ok(RoomPackagesProfile::Packages));
        conn.execute_batch("CREATE INDEX unrelated_artifact ON tasks(title);").unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Err(StageError::Schema));
        conn.execute_batch("DROP INDEX unrelated_artifact;
            DROP INDEX idx_room_packages_room_id;
            CREATE INDEX idx_room_packages_room_id ON room_packages(id,room_id);").unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Err(StageError::Schema));
    }

    #[test]
    fn recognizes_both_checkpoint_source_profiles_and_rejects_noncanonical_shape() {
        let conn=Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        conn.execute_batch(crate::db::CHECKPOINT_SOURCE_SCHEMA).unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Ok(RoomPackagesProfile::CheckpointSources));
        conn.execute_batch(crate::room_packages::PACKAGE_SCHEMA).unwrap();
        let both=verify_room_packages_profile(&conn).unwrap();
        assert_eq!(both,RoomPackagesProfile::PackagesAndCheckpointSources);
        assert!(both.has_packages() && both.has_checkpoint_sources());
        conn.execute_batch("DROP TABLE task_workflow_checkpoint_sources;").unwrap();
        let mutated=crate::db::CHECKPOINT_SOURCE_SCHEMA.replace("source_revision > 0","source_revision >= 0");
        assert_ne!(mutated,crate::db::CHECKPOINT_SOURCE_SCHEMA);
        conn.execute_batch(&mutated).unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Err(StageError::Schema));
    }

    #[test]
    fn same_names_with_wrong_package_bytes_check_fail_closed() {
        let conn=Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        let canonical=crate::room_packages::PACKAGE_SCHEMA;
        let changed=canonical.replace("12582912","12582913");
        assert_ne!(changed,canonical);
        conn.execute_batch(&changed).unwrap();
        assert_eq!(verify_room_packages_profile(&conn),Err(StageError::Schema));
    }
}

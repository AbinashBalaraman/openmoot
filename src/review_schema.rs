use rusqlite::{Connection, Result};
#[cfg(feature="sqlite-sqlcipher")]
use rusqlite::{Transaction, TransactionBehavior};
type Obj = (String,String,String);
// Build the allowlist from our compiled-in DDL, never from the input file.
pub(crate) fn definitions() -> Result<Vec<Obj>> {
    let reference=Connection::open_in_memory()?;
    reference.execute_batch(crate::owner_migration::SCHEMA)?;
    reference.execute_batch(crate::chat::CHAT_SCHEMA)?;
    let mut q=reference.prepare("SELECT name,type,sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY name")?;
    let rows=q.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect();
    rows
}
pub(crate) fn present(conn:&Connection,schema:&str) -> Result<bool> {
    let catalog=match schema {"main"=>"main.sqlite_schema","plain"=>"plain.sqlite_schema",_=>return Err(rusqlite::Error::InvalidQuery)};
    let expected=definitions()?;
    let sql=format!("SELECT name,type,sql FROM {catalog} WHERE name=?1 AND name NOT GLOB 'sqlite_*'");
    let mut q=conn.prepare(&sql)?; let mut found=0;
    for obj in &expected {
        let mut rows=q.query([&obj.0])?;
        if let Some(row)=rows.next()? {
            let got:Obj=(row.get(0)?,row.get(1)?,row.get(2)?);
            if &got!=obj{return Err(rusqlite::Error::InvalidQuery);}
            found+=1;
        }
    }
    if found!=0 && found!=expected.len(){return Err(rusqlite::Error::InvalidQuery);}
    Ok(found!=0)
}
pub(crate) fn install_in_tx(conn:&Connection)->Result<()> {
    // Never "finish" an unrecognized partial schema or relabel existing data.
    let was_current=present(conn,"main")?;
    if !was_current {
        crate::owner_migration::migrate(conn)?;
        crate::chat::migrate(conn)?;
    }
    if !present(conn,"main")? {return Err(rusqlite::Error::InvalidQuery);}
    let cut:i64=conn.query_row("SELECT message_id FROM conversation_history_boundary WHERE singleton=1",[],|r|r.get(0))?;
    if cut<0{return Err(rusqlite::Error::InvalidQuery);}
    Ok(())
}
#[cfg(feature="sqlite-sqlcipher")]
pub(crate) fn offline_upgrade(conn:&Connection)->Result<()> {
    let tx=Transaction::new_unchecked(conn,TransactionBehavior::Immediate)?;
    install_in_tx(&tx)?;
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {return Err(rusqlite::Error::InvalidQuery);}
    let ok:String=tx.query_row("PRAGMA integrity_check(1)",[],|r|r.get(0))?;
    if ok!="ok"{return Err(rusqlite::Error::InvalidQuery);}
    tx.commit()
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_private_copy_rolls_back_and_reopens_idempotently() {
        let mut db=Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        { let tx=db.transaction().unwrap(); install_in_tx(&tx).unwrap(); } // interruption before commit
        assert!(!present(&db,"main").unwrap());
        crate::db::initialize_stock_schema(&db).unwrap();
        assert!(present(&db,"main").unwrap());
        db.execute("UPDATE conversation_history_boundary SET message_id=37",[]).unwrap();
        crate::db::initialize_stock_schema(&db).unwrap();
        assert_eq!(db.query_row("SELECT message_id FROM conversation_history_boundary",[],|r|r.get::<_,i64>(0)).unwrap(),37);
    }
    #[test]
    fn partial_legacy_fixture_fails_before_adding_missing_objects() {
        let db=Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();db.execute_batch(crate::chat::CHAT_SCHEMA).unwrap();
        assert!(crate::db::initialize_stock_schema(&db).is_err());
        assert!(!crate::owner_migration::available(&db).unwrap());
        assert_eq!(db.query_row("SELECT count(*) FROM conversation_history_boundary",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
}

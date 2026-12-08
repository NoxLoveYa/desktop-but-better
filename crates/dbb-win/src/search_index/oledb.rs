//! The OLE DB session on the Windows Search provider (the documented route: "Querying the Index Programmatically").
//! Everything here runs on the worker thread, in its multithreaded apartment.

use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Search::{
    CSearchManager, ICommand, ICommandProperties, ICommandText, IDBCreateCommand, IDBCreateSession,
    IDBInitialize, IDataInitialize, IRowset, ISearchManager, DBPROP, DBPROPOPTIONS_OPTIONAL,
    DBPROPSET, DBPROPSTATUS_OK, DBPROP_COMMANDTIMEOUT, MSDAINITIALIZE,
};
use windows::Win32::System::Variant::VARIANT;

use super::{rows, Backend, FileHit};

/// `DBGUID_DEFAULT`: the provider's own SQL dialect (the Windows Search SQL syntax).
const DBGUID_DEFAULT: GUID = GUID::from_u128(0xc8b521fb_5cf3_11ce_ade5_00aa0044773d);

/// `DBPROPSET_ROWSET`: the property set that holds `DBPROP_COMMANDTIMEOUT` (the `windows` crate does not export it).
const DBPROPSET_ROWSET: GUID = GUID::from_u128(0xc8b522be_5cf3_11ce_ade5_00aa0044773d);

/// The command timeout asked of the provider, and the length above which a query is logged as slow.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

/// The most rows one query may return (the SQL carries `TOP 6`; this only bounds a bad string).
const MAX_ROWS: usize = 32;

/// The open session: the command factory, and the data source it belongs to.
struct Session {
    commands: IDBCreateCommand,
    _source: windows::core::IUnknown,
}

pub(super) struct OleDb {
    session: Option<Session>,
    /// The failure of this session was already logged.
    logged: bool,
    com: bool,
}

impl OleDb {
    /// Joins the multithreaded apartment of the worker thread.
    pub(super) fn new() -> Self {
        // SAFETY: a plain call on the thread that will own every COM object made here; balanced in `Drop`.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            log::warn!("launcher files worker: COM did not start: {hr:?}");
        }
        Self {
            session: None,
            logged: false,
            com: hr.is_ok(),
        }
    }

    fn session(&mut self) -> Result<&Session, String> {
        if self.session.is_none() {
            let started = std::time::Instant::now();
            // SAFETY: COM calls on the apartment this thread joined in `new`.
            let session =
                unsafe { open() }.map_err(|e| format!("Windows Search is not available ({e})"))?;
            log::debug!(
                "launcher files: session opened in {} ms",
                started.elapsed().as_millis()
            );
            self.session = Some(session);
        }
        self.session
            .as_ref()
            .ok_or_else(|| "no session".to_string())
    }

    fn run(&mut self, sql: &str) -> Result<Vec<FileHit>, String> {
        let session = self.session()?;
        let started = Instant::now();
        // SAFETY: COM calls on the worker's apartment, on objects this thread made.
        let answer = unsafe { execute(session, sql) };
        if started.elapsed() > COMMAND_TIMEOUT {
            log::debug!(
                "launcher files: a query took {} ms (over the {} s command timeout)",
                started.elapsed().as_millis(),
                COMMAND_TIMEOUT.as_secs()
            );
        }
        answer.map_err(|e| format!("file search failed: {e}"))
    }
}

impl Backend for OleDb {
    fn query(&mut self, sql: &str) -> Result<Vec<FileHit>, String> {
        let answer = self.run(sql);
        if let Err(why) = &answer {
            // The service may have stopped or restarted: the next query makes a new session.
            self.session = None;
            if !self.logged {
                self.logged = true;
                log::info!("launcher files: {why}");
            }
        }
        answer
    }

    fn release(&mut self) {
        self.session = None;
        self.logged = false;
    }
}

impl Drop for OleDb {
    fn drop(&mut self) {
        self.session = None;
        if self.com {
            // SAFETY: balances the successful `CoInitializeEx` of `new`, after every object above is released.
            unsafe { CoUninitialize() };
        }
    }
}

/// Catalog `SystemIndex` of the Search service, to an OLE DB session on it.
///
/// # Safety
/// Must run in a COM apartment.
unsafe fn open() -> Result<Session, String> {
    let manager: ISearchManager = CoCreateInstance(&CSearchManager, None, CLSCTX_LOCAL_SERVER)
        .map_err(at("search manager"))?;
    let catalog = manager
        .GetCatalog(windows::core::w!("SystemIndex"))
        .map_err(at("catalog"))?;
    let helper = catalog.GetQueryHelper().map_err(at("query helper"))?;
    let connection = helper.ConnectionString().map_err(at("connection string"))?;
    let init: windows::core::Result<IDataInitialize> =
        CoCreateInstance(&MSDAINITIALIZE, None, CLSCTX_INPROC_SERVER);
    let mut source = None;
    let got = init.and_then(|init| {
        init.GetDataSource(
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER.0,
            PCWSTR(connection.0),
            &IDBInitialize::IID,
            &mut source,
        )
    });
    // The string came from the helper in COM task memory.
    CoTaskMemFree(Some(connection.0 as *const _));
    got.map_err(at("data source"))?;
    let source = source.ok_or("data source: no object")?;
    let initialize: IDBInitialize = source.cast().map_err(at("data source interface"))?;
    initialize.Initialize().map_err(at("initialize"))?;
    let create: IDBCreateSession = source.cast().map_err(at("session factory"))?;
    let session = create
        .CreateSession(None::<&windows::core::IUnknown>, &IDBCreateCommand::IID)
        .map_err(at("session"))?;
    let commands = session.cast().map_err(at("command factory"))?;
    Ok(Session {
        commands,
        _source: source,
    })
}

/// Names the step that failed.
fn at(step: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("{step}: {e}")
}

/// Asks the provider to stop the command after [`COMMAND_TIMEOUT`] (`DBPROP_COMMANDTIMEOUT`, optional). A provider that
/// refuses the property, or does not have it, keeps working: the outcome only goes to the `debug` log.
///
/// # Safety
/// Must run in the COM apartment that made `command`.
unsafe fn set_timeout(command: &ICommandText) {
    let Ok(properties) = command.cast::<ICommandProperties>() else {
        log::debug!("launcher files: the command has no ICommandProperties; no timeout set");
        return;
    };
    let seconds = i32::try_from(COMMAND_TIMEOUT.as_secs()).unwrap_or(i32::MAX);
    let mut timeout = DBPROP {
        dwPropertyID: DBPROP_COMMANDTIMEOUT.0 as u32,
        dwOptions: DBPROPOPTIONS_OPTIONAL.0 as u32,
        vValue: VARIANT::from(seconds),
        ..Default::default()
    };
    let set = DBPROPSET {
        rgProperties: &mut timeout,
        cProperties: 1,
        guidPropertySet: DBPROPSET_ROWSET,
    };
    match properties.SetProperties(&[set]) {
        Ok(()) if timeout.dwStatus == DBPROPSTATUS_OK.0 as u32 => {}
        Ok(()) => log::debug!(
            "launcher files: the provider did not take the command timeout (status {})",
            timeout.dwStatus
        ),
        Err(e) => log::debug!("launcher files: the command timeout was refused: {e}"),
    }
}

/// One command on the session: set the text, execute, read the rowset.
///
/// # Safety
/// Must run in the COM apartment that made `session`.
unsafe fn execute(session: &Session, sql: &str) -> windows::core::Result<Vec<FileHit>> {
    let text: ICommandText = session
        .commands
        .CreateCommand(None::<&windows::core::IUnknown>, &ICommandText::IID)?
        .cast()?;
    text.SetCommandText(&DBGUID_DEFAULT, &HSTRING::from(sql))?;
    set_timeout(&text);
    let command: ICommand = text.cast()?;
    let mut rowset = None;
    command.Execute(
        None::<&windows::core::IUnknown>,
        &IRowset::IID,
        None,
        None,
        Some(&mut rowset),
    )?;
    let rowset: IRowset = rowset
        .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?
        .cast()?;
    rows::read(&rowset, MAX_ROWS)
}

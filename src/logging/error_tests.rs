use super::*;
use windows::Win32::Foundation::E_INVALIDARG;

#[test]
fn source_categories_and_codes_keep_typed_errors_and_input_metadata() {
    let classification = || ClassifiedError::new("sheet_header_error", "Reading sheet");
    let io = anyhow::Error::new(std::io::Error::from_raw_os_error(5)).context(classification());
    let report = ErrorReport::new("load", &io);
    assert_eq!(report.detail.kind, "permission_denied");
    assert_eq!(report.code, Some(5));

    let json = serde_json::from_str::<u32>("[]").unwrap_err();
    let error = anyhow::Error::new(json).context(classification());
    assert_eq!(ErrorReport::new("load", &error).detail.kind, "json_data");
    let detail = InputDiagnostic {
        operation: "preset_import",
        kind: "invalid_property",
        field: Some("material"),
        index: Some(2),
        item_id: None,
    };
    let error = error.context(InputContext::new(
        "Original input detail".to_owned(),
        detail,
    ));
    let report = ErrorReport::new("load", &error);
    assert_eq!(report.detail.kind, "invalid_property");
    assert_eq!(report.detail.index, Some(2));
    assert_eq!(report.serde_category, Some("data"));
    assert!(format!("{error:#}").starts_with("Original input detail: Reading sheet"));

    let error = anyhow::Error::new(windows::core::Error::from_hresult(E_INVALIDARG))
        .context(classification());
    let report = ErrorReport::new("load", &error);
    assert_eq!(report.detail.kind, "invalid_argument");
    assert_eq!(report.code, Some(E_INVALIDARG.0));
    let sqlite = ClassifiedError::new("sqlite_not_database", "Existing SQLite text")
        .with_sqlite_code(libsqlite3_sys::SQLITE_NOTADB)
        .into();
    assert_eq!(hresult(&sqlite), None);
    assert_eq!(
        ErrorReport::new("estate_load", &sqlite).code,
        Some(libsqlite3_sys::SQLITE_NOTADB)
    );
}

#[test]
fn shader_compiler_and_binary_readers_return_distinct_safe_causes() {
    let error = crate::renderer::shaders::compile_hlsl(
        "float4 main() : SV_Target { return UNDECLARED_TEST_VALUE; }",
        "main",
        "ps_5_0",
    )
    .unwrap_err();
    let report = ErrorReport::new("renderer_create", &error);
    assert_eq!(report.detail.kind, "shader_compile_error");
    assert!(hresult(&error).is_some_and(|hr| hr.is_err()));
    assert_eq!(report.code, hresult(&error).map(|hr| hr.0));
    assert!(error.to_string().contains("UNDECLARED_TEST_VALUE"));
    assert_eq!(error.chain().count(), 1);
    let err = crate::renderer::shaders::parse_dxbc_isgn(&[])
        .err()
        .unwrap();
    assert_eq!(error_kind(&err), "invalid_dxbc_header");
    assert_eq!(err.to_string(), "Invalid DXBC bytecode");
    let err = crate::assets::exd_fast::parse_exh(&[]).err().unwrap();
    assert_eq!(error_kind(&err), "invalid_exh_header");
}

#[test]
fn sqpack_diagnostics_use_typed_causes_without_logging_resource_names() {
    let missing = anyhow::Error::from(physis::Error::FileNotFound {
        path: "untrusted-resource".to_owned(),
    })
    .context("Missing EXH");
    assert_eq!(
        ErrorReport::new("game_assets_open", &missing).detail.kind,
        "sqpack_file_not_found"
    );
    assert_eq!(
        format!("{missing:#}"),
        "Missing EXH: file not found: untrusted-resource"
    );
    let compressed =
        anyhow::Error::from(physis::Error::Zlib(-3)).context("Failed to decompress SqPack block");
    let report = ErrorReport::new("game_assets_open", &compressed);
    assert_eq!(report.detail.kind, "game_data_decompression_error");
    assert_eq!(report.code, Some(-3));
    let io = anyhow::Error::from(physis::Error::Io(std::io::Error::from_raw_os_error(5)));
    let report = ErrorReport::new("game_assets_open", &io);
    assert_eq!(report.detail.kind, "permission_denied");
    assert_eq!(report.code, Some(5));
}

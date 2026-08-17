use serde_json::Value;

const HTTP_METHODS: [&str; 8] = [
    "delete", "get", "head", "options", "patch", "post", "put", "trace",
];
const CMD_PALETTE_ACTIONS_PATH: &str = "/cmd-palette-actions";
const CMD_PALETTE_ACTION_PATH: &str = "/cmd-palette-actions/{cmd_palette_action_id}";
const PROFILE_CMD_PALETTE_PATH: &str = "/profiles/{profile_name}/cmd-palette";
const CMD_PALETTE_ACTIONS_TAG: &str = "cmd-palette-actions";
const PROFILES_PATH: &str = "/profiles";
const PROFILE_PROJECTS_PATH: &str = "/profiles/projects";
const PROFILE_PATH: &str = "/profiles/{profile_name}";
const PROFILE_FILE_FILTER_PATH: &str = "/profiles/{profile_name}/file-filter";
const PROFILE_PROJECT_PATH: &str = "/profiles/{profile_name}/projects/{project_id}";
const PROFILE_PROJECT_APPEARANCE_PATH: &str =
    "/profiles/{profile_name}/projects/{project_id}/appearance";
const PROFILE_PROJECT_COLLECTION_PATH: &str = "/profiles/{profile_name}/projects";
const ACTIVE_PROFILE_PATH: &str = "/profiles/active";

type GroupedErrorResponseCase = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

const ERROR_RESPONSE_CASES: &[GroupedErrorResponseCase] = &[
    (
        "/fs/list",
        "get",
        &["400", "403", "404", "500", "503"],
        "ListFilesApiError",
    ),
    (
        "/fs/read",
        "get",
        &["400", "403", "404", "413", "500", "503"],
        "ReadFileApiError",
    ),
    (
        "/fs/upload",
        "post",
        &["400", "403", "404", "409", "413", "415", "500", "503"],
        "UploadFileApiError",
    ),
    (
        CMD_PALETTE_ACTIONS_PATH,
        "get",
        &["500"],
        "GetCmdPaletteActionsApiError",
    ),
    (
        CMD_PALETTE_ACTIONS_PATH,
        "post",
        &["400", "409", "500"],
        "CreateCmdPaletteActionApiError",
    ),
    (
        CMD_PALETTE_ACTION_PATH,
        "put",
        &["400", "404", "409", "500"],
        "UpdateCmdPaletteActionApiError",
    ),
    (
        CMD_PALETTE_ACTION_PATH,
        "delete",
        &["404", "409", "500"],
        "DeleteCmdPaletteActionApiError",
    ),
    (PROFILES_PATH, "get", &["500"], "GetProfilesApiError"),
    (
        PROFILES_PATH,
        "post",
        &["409", "500"],
        "CreateProfileApiError",
    ),
    (
        PROFILE_CMD_PALETTE_PATH,
        "get",
        &["404", "500"],
        "GetProfileCmdPaletteApiError",
    ),
    (
        PROFILE_CMD_PALETTE_PATH,
        "put",
        &["400", "404", "500"],
        "ReplaceProfileCmdPaletteApiError",
    ),
    ("/projects", "get", &["503"], "ListProjectsApiError"),
    (
        PROFILE_PROJECTS_PATH,
        "patch",
        &["404", "409", "500"],
        "MoveProfileProjectApiError",
    ),
    (
        PROFILE_PROJECTS_PATH,
        "delete",
        &["404", "500"],
        "DeleteProfileApiError",
    ),
    (
        PROFILE_PATH,
        "delete",
        &["404", "500"],
        "DeleteProfileApiError",
    ),
    (
        PROFILE_FILE_FILTER_PATH,
        "patch",
        &["404", "500"],
        "SetProfileFileFilterApiError",
    ),
    (
        PROFILE_PROJECT_PATH,
        "delete",
        &["404", "500"],
        "DeleteProfileProjectApiError",
    ),
    (
        PROFILE_PROJECT_APPEARANCE_PATH,
        "patch",
        &["404", "500"],
        "SetProfileProjectAppearanceApiError",
    ),
    (
        PROFILE_PROJECT_COLLECTION_PATH,
        "post",
        &["404", "500"],
        "AddProfileProjectsApiError",
    ),
    (
        ACTIVE_PROFILE_PATH,
        "post",
        &["404", "500"],
        "SetActiveProfileApiError",
    ),
    (
        ACTIVE_PROFILE_PATH,
        "delete",
        &["404", "500"],
        "DeleteProfileApiError",
    ),
];

type OperationCase = (&'static str, &'static str, &'static str);
type OperationGroup = (&'static str, &'static [OperationCase]);

const EXPECTED_OPERATION_GROUPS: &[OperationGroup] = &[
    (
        "files",
        &[
            ("/fs/list", "get", "listFiles"),
            ("/fs/read", "get", "readFile"),
            ("/fs/upload-constraints", "get", "getUploadFileConstraints"),
            ("/fs/upload", "post", "uploadFile"),
        ],
    ),
    ("projects", &[("/projects", "get", "listProjects")]),
    (
        CMD_PALETTE_ACTIONS_TAG,
        &[
            (CMD_PALETTE_ACTIONS_PATH, "get", "getCmdPaletteActions"),
            (CMD_PALETTE_ACTIONS_PATH, "post", "createCmdPaletteAction"),
            (CMD_PALETTE_ACTION_PATH, "put", "updateCmdPaletteAction"),
            (CMD_PALETTE_ACTION_PATH, "delete", "deleteCmdPaletteAction"),
            (PROFILE_CMD_PALETTE_PATH, "get", "getProfileCmdPalette"),
            (PROFILE_CMD_PALETTE_PATH, "put", "replaceProfileCmdPalette"),
        ],
    ),
    (
        "profiles",
        &[
            (PROFILES_PATH, "get", "getProfiles"),
            (PROFILES_PATH, "post", "createProfile"),
            (PROFILE_PROJECTS_PATH, "patch", "moveProfileProject"),
            (PROFILE_PROJECTS_PATH, "delete", "deleteProjectsProfile"),
            (PROFILE_PATH, "delete", "deleteProfile"),
            (PROFILE_FILE_FILTER_PATH, "patch", "setProfileFileFilter"),
            (PROFILE_PROJECT_PATH, "delete", "deleteProfileProject"),
            (
                PROFILE_PROJECT_APPEARANCE_PATH,
                "patch",
                "setProfileProjectAppearance",
            ),
            (
                PROFILE_PROJECT_COLLECTION_PATH,
                "post",
                "addProfileProjects",
            ),
            (ACTIVE_PROFILE_PATH, "post", "setActiveProfile"),
            (ACTIVE_PROFILE_PATH, "delete", "deleteActiveProfile"),
        ],
    ),
];

#[test]
fn document_contains_every_application_http_operation_once() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;
    let paths = document["paths"].as_object().expect("OpenAPI paths object");

    assert_eq!(paths.len(), 16);
    let expected_operation_count = EXPECTED_OPERATION_GROUPS
        .iter()
        .map(|(_, operations)| operations.len())
        .sum::<usize>();
    assert_eq!(
        paths
            .values()
            .map(|path| {
                path.as_object()
                    .expect("OpenAPI path item")
                    .keys()
                    .filter(|method| HTTP_METHODS.contains(&method.as_str()))
                    .count()
            })
            .sum::<usize>(),
        expected_operation_count,
    );
    assert!(!paths.contains_key("/ws"));

    for &(tag, operations) in EXPECTED_OPERATION_GROUPS {
        for &(path, method, operation_id) in operations {
            let operation = &document["paths"][path][method];
            assert_eq!(operation["operationId"], operation_id, "{method} {path}");
            assert_eq!(
                operation["tags"],
                serde_json::json!([tag]),
                "{method} {path}"
            );
        }
    }

    Ok(())
}

#[test]
fn document_uses_shared_wire_request_and_success_schemas() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;

    for (path, method, schema) in [
        (CMD_PALETTE_ACTIONS_PATH, "post", "CmdPaletteActionRequest"),
        (CMD_PALETTE_ACTION_PATH, "put", "CmdPaletteActionRequest"),
        (
            PROFILE_CMD_PALETTE_PATH,
            "put",
            "ReplaceProfileCmdPaletteRequest",
        ),
        (PROFILES_PATH, "post", "CreateProfileRequest"),
        (PROFILE_PROJECTS_PATH, "patch", "MoveProfileProjectRequest"),
        (
            PROFILE_FILE_FILTER_PATH,
            "patch",
            "SetProfileFileFilterRequest",
        ),
        (
            PROFILE_PROJECT_APPEARANCE_PATH,
            "patch",
            "SetProfileProjectAppearanceRequest",
        ),
        (
            PROFILE_PROJECT_COLLECTION_PATH,
            "post",
            "AddProfileProjectsRequest",
        ),
        (ACTIVE_PROFILE_PATH, "post", "SetActiveProfileRequest"),
    ] {
        assert_eq!(
            document["paths"][path][method]["requestBody"]["content"]["application/json"]["schema"]
                ["$ref"],
            schema_reference(schema),
            "{method} {path}",
        );
    }

    for (path, method, status, schema) in [
        ("/fs/list", "get", "200", "FileListingDto"),
        (
            "/fs/upload-constraints",
            "get",
            "200",
            "UploadFileConstraintsDto",
        ),
        ("/fs/upload", "post", "201", "UploadedFileDto"),
        (
            CMD_PALETTE_ACTIONS_PATH,
            "get",
            "200",
            "CmdPaletteActionsDto",
        ),
        (
            CMD_PALETTE_ACTIONS_PATH,
            "post",
            "201",
            "CmdPaletteActionDto",
        ),
        (CMD_PALETTE_ACTION_PATH, "put", "200", "CmdPaletteActionDto"),
        (
            PROFILE_CMD_PALETTE_PATH,
            "get",
            "200",
            "ProfileCmdPaletteDto",
        ),
        (
            PROFILE_CMD_PALETTE_PATH,
            "put",
            "200",
            "ProfileCmdPaletteDto",
        ),
        (PROFILES_PATH, "get", "200", "ProfilesDto"),
    ] {
        assert_eq!(
            json_response_schema(&document, path, method, status)["$ref"],
            schema_reference(schema),
            "{method} {path} -> {status}",
        );
    }

    let projects_schema = json_response_schema(&document, "/projects", "get", "200");
    assert_eq!(projects_schema["type"], "array");
    assert_eq!(
        projects_schema["items"]["$ref"],
        schema_reference("ProjectDto"),
    );
    assert_eq!(
        document["paths"]["/fs/upload"]["post"]["requestBody"]["content"]["multipart/form-data"]["schema"]
            ["$ref"],
        schema_reference("UploadFileRequest"),
    );
    let upload_schema = &document["components"]["schemas"]["UploadFileRequest"];
    assert_eq!(upload_schema["required"], serde_json::json!(["file"]));
    assert_eq!(upload_schema["properties"]["file"]["type"], "string");
    assert_eq!(upload_schema["properties"]["file"]["format"], "binary");

    Ok(())
}

#[test]
fn document_uses_endpoint_error_envelopes() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;

    assert_grouped_error_responses(&document, ERROR_RESPONSE_CASES);
    assert_error_schemas(&document);

    Ok(())
}

fn assert_grouped_error_responses(document: &Value, cases: &[GroupedErrorResponseCase]) {
    for (path, method, statuses, schema) in cases {
        for status in *statuses {
            assert_eq!(
                json_response_schema(document, path, method, status)["$ref"],
                schema_reference(schema),
                "{method} {path} -> {status}",
            );
            assert!(
                document["components"]["schemas"][schema].is_object(),
                "missing {schema}",
            );
        }
    }
}

fn assert_error_schemas(document: &Value) {
    let error_schema = &document["components"]["schemas"]["ApiErrorBody"];
    assert_eq!(error_schema["required"], serde_json::json!(["error"]));
    assert_eq!(error_schema["properties"]["error"]["type"], "string");
    assert_eq!(
        error_schema["properties"]["path"]["type"],
        serde_json::json!(["string", "null"]),
    );
}

fn json_response_schema<'document>(
    document: &'document Value,
    path: &str,
    method: &str,
    status: &str,
) -> &'document Value {
    &document["paths"][path][method]["responses"][status]["content"]["application/json"]["schema"]
}

fn schema_reference(schema: &str) -> String {
    format!("#/components/schemas/{schema}")
}

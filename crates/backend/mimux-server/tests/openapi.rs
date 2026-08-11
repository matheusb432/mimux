use serde_json::Value;

const HTTP_METHODS: [&str; 8] = [
    "delete", "get", "head", "options", "patch", "post", "put", "trace",
];

#[test]
fn document_contains_every_application_http_operation_once() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;
    let paths = document["paths"].as_object().expect("OpenAPI paths object");
    let expected_operations = [
        ("/fs/list", "get", "listFilesV1", "files"),
        ("/fs/read", "get", "readFileV1", "files"),
        (
            "/fs/v2/compatibility",
            "get",
            "checkFilesV2Compatibility",
            "files",
        ),
        ("/fs/v2/list", "get", "listFilesV2", "files"),
        ("/fs/v2/read", "get", "readFileV2", "files"),
        ("/projects", "get", "listProjects", "projects"),
        ("/profiles", "get", "getProfiles", "profiles"),
        ("/profiles", "post", "createProfile", "profiles"),
        (
            "/profiles/projects",
            "patch",
            "moveProfileProject",
            "profiles",
        ),
        (
            "/profiles/projects",
            "delete",
            "deleteProjectsProfile",
            "profiles",
        ),
        (
            "/profiles/{profile_name}",
            "delete",
            "deleteProfile",
            "profiles",
        ),
        (
            "/profiles/{profile_name}/file-access",
            "patch",
            "setProfileFileAccess",
            "profiles",
        ),
        (
            "/profiles/{profile_name}/projects/{project_id}",
            "delete",
            "deleteProfileProject",
            "profiles",
        ),
        (
            "/profiles/{profile_name}/projects/{project_id}/appearance",
            "patch",
            "setProfileProjectAppearance",
            "profiles",
        ),
        (
            "/profiles/{profile_name}/projects",
            "post",
            "addProfileProjects",
            "profiles",
        ),
        ("/profiles/active", "post", "setActiveProfile", "profiles"),
        (
            "/profiles/active",
            "delete",
            "deleteActiveProfile",
            "profiles",
        ),
    ];

    assert_eq!(paths.len(), 14);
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
        expected_operations.len(),
    );
    assert!(!paths.contains_key("/ws"));

    for (path, method, operation_id, tag) in expected_operations {
        let operation = &document["paths"][path][method];
        assert_eq!(operation["operationId"], operation_id, "{method} {path}");
        assert_eq!(
            operation["tags"],
            serde_json::json!([tag]),
            "{method} {path}"
        );
    }

    Ok(())
}

#[test]
fn document_uses_shared_wire_request_and_success_schemas() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;

    for (path, method, schema) in [
        ("/profiles", "post", "CreateProfileRequest"),
        ("/profiles/projects", "patch", "MoveProfileProjectRequest"),
        (
            "/profiles/{profile_name}/file-access",
            "patch",
            "SetProfileFileAccessRequest",
        ),
        (
            "/profiles/{profile_name}/projects/{project_id}/appearance",
            "patch",
            "SetProfileProjectAppearanceRequest",
        ),
        (
            "/profiles/{profile_name}/projects",
            "post",
            "AddProfileProjectsRequest",
        ),
        ("/profiles/active", "post", "SetActiveProfileRequest"),
    ] {
        assert_eq!(
            document["paths"][path][method]["requestBody"]["content"]["application/json"]["schema"]
                ["$ref"],
            schema_reference(schema),
            "{method} {path}",
        );
    }

    for (path, method, status, schema) in [
        ("/fs/list", "get", "200", "FileListingV1Dto"),
        ("/fs/v2/list", "get", "200", "FileListingV2Dto"),
        ("/profiles", "get", "200", "ProfilesDto"),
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

    Ok(())
}

#[test]
fn document_uses_endpoint_error_envelopes() -> serde_json::Result<()> {
    let document = serde_json::to_value(mimux_server::openapi_document())?;

    for (path, method, statuses) in [
        ("/fs/list", "get", &["400", "403", "404", "500", "503"][..]),
        (
            "/fs/read",
            "get",
            &["400", "403", "404", "413", "500", "503"][..],
        ),
        (
            "/fs/v2/list",
            "get",
            &["400", "403", "404", "500", "503"][..],
        ),
        (
            "/fs/v2/read",
            "get",
            &["400", "403", "404", "413", "500", "503"][..],
        ),
        ("/projects", "get", &["500"][..]),
        ("/profiles/projects", "patch", &["404", "409", "500"][..]),
        ("/profiles/projects", "delete", &["404", "500"][..]),
        ("/profiles/{profile_name}", "delete", &["404", "500"][..]),
        (
            "/profiles/{profile_name}/file-access",
            "patch",
            &["404", "500"][..],
        ),
        (
            "/profiles/{profile_name}/projects/{project_id}",
            "delete",
            &["404", "500"][..],
        ),
        (
            "/profiles/{profile_name}/projects/{project_id}/appearance",
            "patch",
            &["404", "500"][..],
        ),
        (
            "/profiles/{profile_name}/projects",
            "post",
            &["404", "500"][..],
        ),
        ("/profiles/active", "post", &["404", "500"][..]),
        ("/profiles/active", "delete", &["404", "500"][..]),
    ] {
        for status in statuses {
            assert_eq!(
                json_response_schema(&document, path, method, status)["$ref"],
                schema_reference("ApiErrorBody"),
                "{method} {path} -> {status}",
            );
        }
    }

    for (method, status, schema) in [
        ("get", "500", "GetProfilesApiError"),
        ("post", "409", "CreateProfileApiError"),
        ("post", "500", "CreateProfileApiError"),
    ] {
        assert_eq!(
            json_response_schema(&document, "/profiles", method, status)["$ref"],
            schema_reference(schema),
            "{method} /profiles -> {status}",
        );
    }

    let error_schema = &document["components"]["schemas"]["ApiErrorBody"];
    assert_eq!(error_schema["required"], serde_json::json!(["error"]));
    assert_eq!(error_schema["properties"]["error"]["type"], "string");
    assert_eq!(
        error_schema["properties"]["path"]["type"],
        serde_json::json!(["string", "null"]),
    );
    assert!(document["components"]["schemas"]["GetProfilesApiError"].is_object());
    assert!(document["components"]["schemas"]["CreateProfileApiError"].is_object());

    Ok(())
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

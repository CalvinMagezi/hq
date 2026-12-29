use super::*;

/// A cut-down copy of the shape Google publishes.
pub(crate) fn sample(root: &str) -> Value {
    let id = json!({"location": "path", "required": true, "description": "The file. More."});
    let q = json!({"location": "query"});
    json!({
        "rootUrl": format!("{root}/"),
        "servicePath": "drive/v3/",
        "parameters": {"fields": q, "alt": q, "key": q, "access_token": q},
        "resources": {"files": {"methods": {
            "list": {"httpMethod": "GET", "path": "files", "parameters": {"q": q, "spaces": q}},
            "get": {"httpMethod": "GET", "path": "files/{fileId}", "parameters": {"fileId": id}},
            "delete": {"httpMethod": "DELETE", "path": "files/{fileId}", "parameters": {"fileId": id}},
            "update": {"httpMethod": "PATCH", "path": "files/{fileId}", "request": {},
                "mediaUpload": {"protocols": {"simple": {"path": "/upload/drive/v3/files/{fileId}"}}},
                "parameters": {"fileId": id, "addParents": q}},
            "create": {"httpMethod": "POST", "path": "files", "request": {},
                "mediaUpload": {"protocols": {"simple": {"path": "/upload/drive/v3/files"}}}}
        }}}
    })
}

fn service() -> Service {
    Service::read("drive", &sample("https://www.googleapis.com")).unwrap()
}

fn url(method: &str, params: Value, file: bool) -> Result<String> {
    let given = params.as_object().unwrap().clone();
    Ok(service().method(method)?.url(&given, file)?.into())
}

#[test]
fn a_call_becomes_the_right_address() {
    assert_eq!(
        url(
            "drive.files.get",
            json!({"fileId": "a b/c", "fields": "id,name"}),
            false
        )
        .unwrap(),
        "https://www.googleapis.com/drive/v3/files/a%20b%2Fc?fields=id%2Cname"
    );
    assert_eq!(
        url("drive.files.create", json!({}), true).unwrap(),
        "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart"
    );
}

#[test]
fn a_wrong_call_says_what_is_right() {
    let says = |r: Result<String>, what: &str| {
        let e = r.unwrap_err().to_string();
        assert!(e.contains(what), "{e}");
    };
    says(url("drive.files.get", json!({}), false), "fileId");
    says(
        url("drive.files.list", json!({"query": "x"}), false),
        "spaces",
    );
    says(
        url("drive.folders.list", json!({}), false),
        "drive.files.list",
    );
    says(url("drive.files.list", json!({}), true), "no file");
    // A path cannot be climbed out of, and nobody hands in a key of their own.
    says(
        url("drive.files.get", json!({"fileId": "../../x"}), false),
        "not an id",
    );
    says(
        url("drive.files.list", json!({"access_token": "x"}), false),
        "no parameter",
    );
}

#[test]
fn help_names_what_a_method_takes() {
    let help = service()
        .method("drive.files.get")
        .unwrap()
        .help("drive.files.get");
    assert_eq!(help["params"]["fileId"], "Required. The file");
    assert_eq!(service().names().len(), 5);
}

/// Every method the rules let through unasked exists in Google's real descriptions, and every one
/// taken for a look really is a GET.
#[tokio::test]
#[ignore = "reads Google's public descriptions; run with -- --ignored real_descriptions"]
async fn the_rules_fit_the_real_descriptions() {
    use super::super::care;
    for (name, _) in SERVICES {
        let service = service_named(name).await;
        for (method, d) in &service.methods {
            let last = method.rsplit('.').next().unwrap();
            if care::LOOKS.contains(&last) && !care::LOOKS_WITH_POST.contains(&method.as_str()) {
                assert_eq!(d.verb, Method::GET, "{method}");
            }
        }
        for method in care::PRIVATE.iter().chain(care::LOOKS_WITH_POST) {
            if method.split('.').next() == Some(name) {
                service.method(method).unwrap();
            }
        }
    }
}

async fn service_named(name: &str) -> Arc<Service> {
    super::service(&format!("{name}.x")).await.unwrap()
}

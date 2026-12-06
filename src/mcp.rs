use crate::{config::Paths, contracts, rpc};
use anyhow::Result;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
};
use serde_json::{Value, json};

#[derive(Clone)]
struct Mcp {
    paths: Paths,
}
fn definition(v: &contracts::Tool) -> Tool {
    let mut t = Tool::new(
        v.name.clone(),
        v.description.clone(),
        v.input.as_object().unwrap().clone(),
    );
    t.annotations =
        Some(serde_json::from_value(v.annotations.clone()).expect("generated annotations"));
    t
}
impl ServerHandler for Mcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("lightroom-mcp", env!("CARGO_PKG_VERSION"))
                    .with_title("Lightroom MCP"),
            )
            .with_instructions(include_str!("mcp_instructions.txt"))
    }
    fn get_tool(&self, name: &str) -> Option<Tool> {
        contracts::get(name).ok().map(definition)
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: contracts::tools().iter().map(definition).collect(),
            ..Default::default()
        })
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        let args = Value::Object(request.arguments.unwrap_or_default());
        let mut envelope = match contracts::validate(&name, &args) {
            Err(e) => crate::error("INVALID_ARGUMENT", e.to_string()),
            Ok(_) => {
                match rpc::call(&self.paths, "tool", json!({"name":name,"arguments":args})).await {
                    Ok(v) => v,
                    Err(e) => crate::error("COMPANION_UNAVAILABLE", e.to_string()),
                }
            }
        };
        let image = envelope
            .get_mut("result")
            .and_then(Value::as_object_mut)
            .and_then(|r| r.remove("image"));
        let failed = envelope["ok"] != true;
        let mut result = CallToolResult::structured(envelope);
        result.is_error = Some(failed);
        if let Some(image) = image {
            let content =
                json!({"type":"image","mimeType":image["mime_type"],"data":image["data"]});
            match serde_json::from_value(content) {
                Ok(block) => result.content.push(block),
                Err(_) => {
                    return Ok(CallToolResult::structured_error(crate::error(
                        "INVALID_PREVIEW",
                        "Lightroom returned an invalid image block",
                    ))
                    .into());
                }
            }
        }
        Ok(result.into())
    }
}
pub async fn run(paths: Paths) -> Result<()> {
    let service = Mcp { paths }.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Definitions are sent to the model on every turn; keep them from growing back.
    #[test]
    fn tools_list_payload_stays_small() {
        let tools = contracts::tools().iter().map(definition).collect();
        let payload = serde_json::to_vec(&ListToolsResult {
            tools,
            ..Default::default()
        })
        .unwrap();
        if let Ok(path) = std::env::var("LIGHTROOM_MCP_TOOLS_LIST_DUMP") {
            std::fs::write(path, &payload).unwrap();
        }
        assert!(
            payload.len() <= 58 * 1024,
            "tools/list is {} bytes",
            payload.len()
        );
    }
}

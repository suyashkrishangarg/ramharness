use super::build_chat_completions_request;
use super::convert_messages;
use super::convert_tools;
use crate::client_common::Prompt;
use codex_api::ChatContent;
use codex_api::ChatContentPart;
use codex_api::ChatMessage;
use codex_protocol::models::BaseInstructions;
use codex_protocol::models::ContentItem;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::models::ResponseItem;
use codex_tools::FreeformTool;
use codex_tools::FreeformToolFormat;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolSpec;
use pretty_assertions::assert_eq;
use serde_json::json;

fn function_tool(name: &str) -> ToolSpec {
    ToolSpec::Function(ResponsesApiTool {
        name: name.to_string(),
        description: "run a command".to_string(),
        strict: false,
        defer_loading: None,
        parameters: JsonSchema::default(),
        output_schema: None,
    })
}

fn freeform_tool(name: &str) -> ToolSpec {
    ToolSpec::Freeform(FreeformTool {
        name: name.to_string(),
        description: "raw patch input".to_string(),
        defer_loading: None,
        format: FreeformToolFormat {
            r#type: "grammar".to_string(),
            syntax: "lark".to_string(),
            definition: "start: patch".to_string(),
        },
    })
}

fn prompt_with(input: Vec<ResponseItem>, tools: Vec<ToolSpec>) -> Prompt {
    Prompt {
        input,
        tools: tools.into(),
        parallel_tool_calls: true,
        base_instructions: BaseInstructions {
            text: "be helpful".to_string(),
            ..Default::default()
        },
        ..Prompt::default()
    }
}

#[test]
fn messages_hoist_instructions_and_merge_assistant_tool_calls() {
    let prompt = prompt_with(
        vec![
            ResponseItem::Message {
                encrypted_content: None,
                status: None,
                id: None,
                role: "user".to_string(),
                content: vec![ContentItem::InputText {
                    text: "list files".to_string(),
                }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::Message {
                encrypted_content: None,
                status: None,
                id: None,
                role: "assistant".to_string(),
                content: vec![ContentItem::OutputText {
                    text: "on it".to_string(),
                    annotations: None,
                    logprobs: None,
                }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::FunctionCall {
                encrypted_content: None,
                status: None,
                id: None,
                name: "shell".to_string(),
                namespace: None,
                arguments: "{\"cmd\":\"dir\"}".to_string(),
                encrypted_function_args: None,
                call_id: "call_1".to_string(),
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::FunctionCallOutput {
                id: None,
                call_id: Some("call_1".to_string()),
                name: None,
                namespace: None,
                output: FunctionCallOutputPayload::from_text("file.txt".to_string()),
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::Message {
                encrypted_content: None,
                status: None,
                id: None,
                role: "assistant".to_string(),
                content: vec![ContentItem::OutputText {
                    text: "done".to_string(),
                    annotations: None,
                    logprobs: None,
                }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            },
        ],
        vec![function_tool("shell")],
    );

    let messages = convert_messages(&prompt);

    assert_eq!(
        messages,
        vec![
            ChatMessage::system("be helpful"),
            ChatMessage::user("list files"),
            ChatMessage {
                role: "assistant".to_string(),
                content: Some(ChatContent::Text("on it".to_string())),
                tool_calls: Some(vec![codex_api::ChatToolCall::function(
                    "call_1",
                    "shell",
                    "{\"cmd\":\"dir\"}",
                )]),
                tool_call_id: None,
                name: None,
            },
            ChatMessage::tool_result("call_1", "file.txt"),
            ChatMessage::assistant("done"),
        ]
    );
}

#[test]
fn assistant_tool_calls_without_text_are_still_sent() {
    let prompt = prompt_with(
        vec![
            ResponseItem::FunctionCall {
                encrypted_content: None,
                status: None,
                id: None,
                name: "shell".to_string(),
                namespace: None,
                arguments: "{}".to_string(),
                encrypted_function_args: None,
                call_id: "call_1".to_string(),
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::FunctionCallOutput {
                id: None,
                call_id: Some("call_1".to_string()),
                name: None,
                namespace: None,
                output: FunctionCallOutputPayload::from_text("ok".to_string()),
                internal_chat_message_metadata_passthrough: None,
            },
        ],
        vec![function_tool("shell")],
    );

    let messages = convert_messages(&prompt);

    assert_eq!(messages.len(), 3);
    assert!(messages[1].tool_calls.is_some());
    assert_eq!(messages[2], ChatMessage::tool_result("call_1", "ok"));
}

#[test]
fn custom_tool_calls_round_trip_through_the_input_field() {
    let prompt = prompt_with(
        vec![
            ResponseItem::CustomToolCall {
                encrypted_content: None,
                id: None,
                status: None,
                call_id: "call_patch".to_string(),
                name: "apply_patch".to_string(),
                namespace: None,
                input: "*** Begin Patch\n*** End Patch".to_string(),
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::CustomToolCallOutput {
                id: None,
                call_id: "call_patch".to_string(),
                name: Some("apply_patch".to_string()),
                output: FunctionCallOutputPayload::from_text("applied".to_string()),
                internal_chat_message_metadata_passthrough: None,
            },
        ],
        vec![freeform_tool("apply_patch")],
    );

    let messages = convert_messages(&prompt);

    assert_eq!(messages.len(), 3);
    let call = &messages[1]
        .tool_calls
        .as_ref()
        .expect("assistant tool call")[0];
    assert_eq!(call.function.name, "apply_patch");
    assert_eq!(
        call.function.arguments,
        json!({"input": "*** Begin Patch\n*** End Patch"}).to_string()
    );
    assert_eq!(
        messages[2],
        ChatMessage::tool_result("call_patch", "applied")
    );
}

#[test]
fn user_images_become_image_url_parts() {
    let prompt = prompt_with(
        vec![ResponseItem::Message {
            encrypted_content: None,
            status: None,
            id: None,
            role: "user".to_string(),
            content: vec![
                ContentItem::InputText {
                    text: "what is this".to_string(),
                },
                ContentItem::InputImage {
                    image: codex_protocol::models::ImageReference::Inline {
                        image_url: "data:image/png;base64,AAA".to_string(),
                    },
                    detail: None,
                },
            ],
            phase: None,
            internal_chat_message_metadata_passthrough: None,
        }],
        Vec::new(),
    );

    let messages = convert_messages(&prompt);

    assert_eq!(
        messages.last(),
        Some(&ChatMessage::with_parts(
            "user",
            vec![
                ChatContentPart::Text {
                    text: "what is this".to_string()
                },
                ChatContentPart::ImageUrl {
                    image_url: codex_api::ChatImageUrl {
                        url: "data:image/png;base64,AAA".to_string()
                    }
                },
            ],
        ))
    );
}

#[test]
fn unsupported_items_are_skipped_without_failing_the_request() {
    let prompt = prompt_with(
        vec![
            ResponseItem::Reasoning {
                id: None,
                summary: Vec::new(),
                content: None,
                encrypted_content: None,
                internal_chat_message_metadata_passthrough: None,
            },
            ResponseItem::Message {
                encrypted_content: None,
                status: None,
                id: None,
                role: "user".to_string(),
                content: vec![ContentItem::InputText {
                    text: "still here".to_string(),
                }],
                phase: None,
                internal_chat_message_metadata_passthrough: None,
            },
        ],
        Vec::new(),
    );

    let messages = convert_messages(&prompt);

    assert_eq!(
        messages,
        vec![
            ChatMessage::system("be helpful"),
            ChatMessage::user("still here")
        ]
    );
}

#[test]
fn function_and_freeform_tools_are_exposed_and_others_skipped() {
    let tools = vec![
        function_tool("shell"),
        freeform_tool("apply_patch"),
        ToolSpec::WebSearch {
            external_web_access: None,
            indexed_web_access: None,
            filters: None,
            user_location: None,
            search_context_size: None,
            search_content_types: None,
        },
    ];

    let (converted, freeform_tools) = convert_tools(&tools);

    let converted = converted.expect("function tools should be exposed");
    assert_eq!(converted.len(), 2);
    assert_eq!(converted[0].r#type, "function");
    assert_eq!(converted[0].function.name, "shell");
    assert_eq!(converted[1].function.name, "apply_patch");
    assert_eq!(
        converted[1].function.parameters,
        json!({
            "type": "object",
            "properties": {
                "input": {
                    "type": "string",
                    "description": "Raw tool input, passed through unchanged.",
                }
            },
            "required": ["input"],
            "additionalProperties": false,
        })
    );
    assert_eq!(
        freeform_tools,
        std::collections::HashSet::from(["apply_patch".to_string()])
    );
}

#[test]
fn request_keeps_responses_only_fields_out_of_the_chat_body() {
    let prompt = prompt_with(
        vec![ResponseItem::Message {
            encrypted_content: None,
            status: None,
            id: None,
            role: "user".to_string(),
            content: vec![ContentItem::InputText {
                text: "hi".to_string(),
            }],
            phase: None,
            internal_chat_message_metadata_passthrough: None,
        }],
        vec![function_tool("shell")],
    );

    let built = build_chat_completions_request(&prompt, "nim-model");
    let value = serde_json::to_value(&built.request).expect("serialize chat request");

    assert_eq!(
        value,
        json!({
            "model": "nim-model",
            "messages": [
                {"role": "system", "content": "be helpful"},
                {"role": "user", "content": "hi"},
            ],
            "stream": true,
            "stream_options": {"include_usage": true},
            "tools": [{
                "type": "function",
                "function": {
                    "name": "shell",
                    "description": "run a command",
                    "parameters": {},
                    "strict": false,
                },
            }],
            "tool_choice": "auto",
            "parallel_tool_calls": true,
        })
    );
    assert!(built.freeform_tools.is_empty());
    // Nothing Responses-specific leaked into the chat body.
    assert!(!value.as_object().expect("object").contains_key("input"));
    assert!(
        !value
            .as_object()
            .expect("object")
            .contains_key("client_metadata")
    );
}

#[test]
fn prompt_without_tools_omits_tool_fields() {
    let prompt = prompt_with(Vec::new(), Vec::new());
    let built = build_chat_completions_request(&prompt, "nim-model");
    let value = serde_json::to_value(&built.request).expect("serialize chat request");

    let object = value.as_object().expect("object");
    assert!(!object.contains_key("tools"));
    assert!(!object.contains_key("tool_choice"));
    assert!(!object.contains_key("parallel_tool_calls"));
    assert_eq!(
        built.request.messages,
        vec![ChatMessage::system("be helpful")]
    );
}

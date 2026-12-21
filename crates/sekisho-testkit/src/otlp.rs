//! An OTLP trace sink, to see what agentgateway exports (plan 6, task 2):
//! OTLP/gRPC (`TraceService/Export`, served by [`Sink::grpc_service`]) and
//! OTLP/HTTP (`POST /v1/traces`, protobuf), the same way.
//!
//! Each export is kept whole as it arrived: its transport, the request's
//! headers (so a test sees whether the `authorization` of the tracing
//! policy's `backendAuth` came), the resource's attributes and each span's
//! name, IDs, kind, status and attributes. `GET /_otlp/received` lists them,
//! oldest first, and `DELETE /_otlp/received` empties the list.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use prost::Message;
use serde_json::{Map, Value, json};
use tonic::{Request, Status};

/// The generated types, nested by package as they expect.
#[allow(clippy::all, clippy::pedantic, missing_docs)]
pub mod proto {
    pub mod opentelemetry {
        pub mod proto {
            pub mod common {
                pub mod v1 {
                    tonic::include_proto!("opentelemetry.proto.common.v1");
                }
            }
            pub mod resource {
                pub mod v1 {
                    tonic::include_proto!("opentelemetry.proto.resource.v1");
                }
            }
            pub mod trace {
                pub mod v1 {
                    tonic::include_proto!("opentelemetry.proto.trace.v1");
                }
            }
            pub mod collector {
                pub mod trace {
                    pub mod v1 {
                        tonic::include_proto!("opentelemetry.proto.collector.trace.v1");
                    }
                }
            }
        }
    }
}

use proto::opentelemetry::proto::collector::trace::v1::trace_service_server::{
    TraceService, TraceServiceServer,
};
use proto::opentelemetry::proto::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
};
use proto::opentelemetry::proto::common::v1::{AnyValue, KeyValue, any_value};

/// What was exported, oldest first.
#[derive(Clone, Default)]
pub struct Sink(Arc<Mutex<Vec<Value>>>);

impl Sink {
    /// The routes: the HTTP export and the list of what was received.
    pub fn router(&self) -> Router {
        Router::new()
            .route("/v1/traces", axum::routing::post(export_http))
            .route("/_otlp/received", get(received).delete(clear))
            .with_state(self.clone())
    }

    /// The gRPC service, for a tonic server on `:4317`.
    pub fn grpc_service(&self) -> TraceServiceServer<Grpc> {
        TraceServiceServer::new(Grpc(self.clone()))
    }

    fn record(&self, transport: &str, headers: &HeaderMap, request: &ExportTraceServiceRequest) {
        let headers: Map<String, Value> = headers
            .iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    json!(String::from_utf8_lossy(v.as_bytes()).into_owned()),
                )
            })
            .collect();
        let batches: Vec<Value> = request
            .resource_spans
            .iter()
            .map(|resource| {
                let attributes = resource
                    .resource
                    .as_ref()
                    .map(|r| attributes(&r.attributes))
                    .unwrap_or_default();
                let spans: Vec<Value> = resource
                    .scope_spans
                    .iter()
                    .flat_map(|scope| &scope.spans)
                    .map(|span| {
                        json!({
                            "name": span.name,
                            "trace_id": hex(&span.trace_id),
                            "span_id": hex(&span.span_id),
                            "parent_span_id": hex(&span.parent_span_id),
                            "kind": span.kind,
                            "start_unix_nano": span.start_time_unix_nano,
                            "end_unix_nano": span.end_time_unix_nano,
                            "status_code": span.status.as_ref().map(|s| s.code),
                            "status_message": span.status.as_ref().map(|s| s.message.clone()),
                            "flags": span.flags,
                            "attributes": attributes_of(&span.attributes),
                        })
                    })
                    .collect();
                json!({ "resource": attributes, "spans": spans })
            })
            .collect();
        self.0.lock().unwrap().push(json!({
            "transport": transport,
            "headers": headers,
            "batches": batches,
        }));
    }
}

fn attributes(list: &[KeyValue]) -> Map<String, Value> {
    list.iter()
        .map(|kv| (kv.key.clone(), kv.value.as_ref().map_or(Value::Null, value)))
        .collect()
}

fn attributes_of(list: &[KeyValue]) -> Value {
    Value::Object(attributes(list))
}

fn value(v: &AnyValue) -> Value {
    match &v.value {
        Some(any_value::Value::StringValue(s)) => json!(s),
        Some(any_value::Value::BoolValue(b)) => json!(b),
        Some(any_value::Value::IntValue(i)) => json!(i),
        Some(any_value::Value::DoubleValue(d)) => json!(d),
        Some(any_value::Value::ArrayValue(a)) => Value::Array(a.values.iter().map(value).collect()),
        Some(any_value::Value::KvlistValue(l)) => Value::Object(attributes(&l.values)),
        Some(any_value::Value::BytesValue(b)) => json!(hex(b)),
        None => Value::Null,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn received(State(sink): State<Sink>) -> axum::Json<Vec<Value>> {
    axum::Json(sink.0.lock().unwrap().clone())
}

async fn clear(State(sink): State<Sink>) -> StatusCode {
    sink.0.lock().unwrap().clear();
    StatusCode::NO_CONTENT
}

async fn export_http(State(sink): State<Sink>, headers: HeaderMap, body: Bytes) -> Response {
    match ExportTraceServiceRequest::decode(body) {
        Ok(request) => {
            sink.record("http", &headers, &request);
            (
                [(header::CONTENT_TYPE, "application/x-protobuf")],
                ExportTraceServiceResponse::default().encode_to_vec(),
            )
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, format!("not OTLP protobuf: {e}")).into_response(),
    }
}

pub struct Grpc(Sink);

#[tonic::async_trait]
impl TraceService for Grpc {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<tonic::Response<ExportTraceServiceResponse>, Status> {
        let headers = request.metadata().clone().into_headers();
        self.0.record("grpc", &headers, request.get_ref());
        Ok(tonic::Response::new(ExportTraceServiceResponse::default()))
    }
}

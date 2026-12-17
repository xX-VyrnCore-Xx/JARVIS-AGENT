//! `EvaluationService`: serves the latest recorded benchmark summary (`latest.json`, written by `jarvis-eval bench --record`).
//! Read only. The Core reports what the file says; it never computes, estimates or fills in a figure.

use jarvis_contracts::v1::{
    EvaluationDomain, EvaluationError, EvaluationLatestRequest, EvaluationLatestResponse,
    EvaluationRegression, evaluation_service_server::EvaluationService,
};
use serde_json::Value;
use tonic::{Request, Response, Status};

use crate::service::Svc;

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// Builds the response from the summary JSON. A malformed summary is reported as unavailable, not guessed at.
pub(crate) fn summarize(j: &Value) -> EvaluationLatestResponse {
    let num = |v: &Value| v.as_f64();
    EvaluationLatestResponse {
        available: true,
        reason: String::new(),
        dataset_name: text(&j["dataset"]["name"]),
        dataset_version: text(&j["dataset"]["version"]),
        content_hash: text(&j["dataset"]["content_hash"]),
        evaluations_recorded: u32::try_from(j["evaluations_recorded"].as_u64().unwrap_or(0))
            .unwrap_or(u32::MAX),
        results_sha256: text(&j["results_sha256"]),
        fine_tuning: text(&j["fine_tuning"]),
        domains: j["domains"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| EvaluationDomain {
                domain: text(&d["domain"]),
                status: text(&d["validation"]["status"]),
                baseline: num(&d["validation"]["baseline"]),
                rules: num(&d["validation"]["rules"]),
                trained: num(&d["validation"]["trained"]),
                trained_ceiling: num(&d["validation"]["trained_ceiling"]),
                test_rules: num(&d["test"]),
                errors: d["errors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| EvaluationError {
                        example_id: text(&e["id"]),
                        field: text(&e["field"]),
                        expected: e["expected"].to_string(),
                        got: e["got"].to_string(),
                    })
                    .collect(),
            })
            .collect(),
        regressions: j["regressions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| EvaluationRegression {
                domain: text(&r["domain"]),
                predictor: text(&r["predictor"]),
                before: r["before"].as_f64().unwrap_or(0.0),
                after: r["after"].as_f64().unwrap_or(0.0),
            })
            .collect(),
    }
}

fn unavailable(reason: &str) -> EvaluationLatestResponse {
    EvaluationLatestResponse {
        available: false,
        reason: reason.to_owned(),
        ..EvaluationLatestResponse::default()
    }
}

#[tonic::async_trait]
impl EvaluationService for Svc {
    async fn latest(
        &self,
        req: Request<EvaluationLatestRequest>,
    ) -> Result<Response<EvaluationLatestResponse>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "system.read")
            .await?;
        let Some(dir) = self.0.eval_dir.get() else {
            return Ok(Response::new(unavailable(
                "no evaluation directory is configured (--eval-dir)",
            )));
        };
        let body = match std::fs::read_to_string(dir.join("latest.json")) {
            Ok(b) => b,
            Err(_) => {
                return Ok(Response::new(unavailable(
                    "no benchmark has been recorded yet",
                )));
            }
        };
        Ok(Response::new(match serde_json::from_str::<Value>(&body) {
            Ok(j) => summarize(&j),
            Err(_) => unavailable("the recorded benchmark summary is not readable"),
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn absent_figures_stay_absent_and_values_are_not_invented() {
        let j: Value = serde_json::from_str(
            r#"{"dataset":{"name":"d","version":"1","content_hash":"h"},"evaluations_recorded":2,"results_sha256":"s","fine_tuning":"none",
            "domains":[{"domain":"a","validation":{"baseline":null,"rules":0.5,"trained":0.0,"trained_ceiling":0.0,"status":"RUN"},"test":null,"errors":[{"id":"JRV-1","field":"x","expected":"a","got":null}]}],
            "regressions":[{"domain":"a","predictor":"rules","before":0.9,"after":0.5}]}"#,
        )
        .unwrap();
        let r = summarize(&j);
        let d = &r.domains[0];
        assert_eq!((d.baseline, d.rules, d.test_rules), (None, Some(0.5), None));
        assert_eq!(d.errors[0].got, "null");
        assert_eq!(r.regressions[0].after, 0.5);
        assert_eq!(r.evaluations_recorded, 2);
    }
}

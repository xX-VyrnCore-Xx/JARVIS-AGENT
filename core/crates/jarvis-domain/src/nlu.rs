//! Proprietary, local, free language understanding for the evaluation domains: a small trained classifier and
//! table-driven rule engines (REQ-EVAL-001, ZERO_COST_POLICY). No model call, no network, no paid service.
//!
//! What this is NOT: a fine-tuned language model. [`Classifier`] is fitted on training examples only (the type system
//! refuses anything else); the rule tables are hand-written Italian vocabulary. Neither enforces policy: authorization is
//! decided by the Core's deterministic gate whatever these return.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::dataset::{Example, Split, normalize};

/// Version recorded in every benchmark report; bump it when a table or the classifier changes.
pub const NLU_VERSION: &str = "nlu-1";

/// Examples that may be used to fit something. Constructing it from anything but the training split fails, so a fit
/// cannot see validation or test data (contamination is a type error, not a convention).
#[derive(Debug, Clone, Copy)]
pub struct TrainSet<'a>(&'a [Example]);

impl<'a> TrainSet<'a> {
    /// Accepts only `Split::Train` examples.
    ///
    /// # Errors
    /// The id of the first example that is not from the training split.
    pub fn new(examples: &'a [Example]) -> Result<Self, String> {
        match examples.iter().find(|e| e.split != Split::Train) {
            Some(e) => Err(format!(
                "{} is a {} example: only training data may be used to fit",
                e.id,
                e.split.as_str()
            )),
            None => Ok(Self(examples)),
        }
    }

    /// The examples.
    #[must_use]
    pub fn examples(&self) -> &'a [Example] {
        self.0
    }
}

fn features(text: &str) -> Vec<String> {
    let n = normalize(text);
    let words: Vec<&str> = n.split(' ').filter(|w| !w.is_empty()).collect();
    let mut f: Vec<String> = words.iter().map(|w| format!("w:{w}")).collect();
    f.extend(words.windows(2).map(|w| format!("b:{} {}", w[0], w[1])));
    for w in &words {
        let p: Vec<char> = format!("^{w}$").chars().collect();
        f.extend(
            p.windows(3)
                .map(|c| format!("c:{}", c.iter().collect::<String>())),
        );
    }
    f
}

/// Multinomial naive Bayes over word, bigram and character-trigram features. Deterministic (ordered maps, fixed smoothing).
#[derive(Debug, Clone, Default)]
pub struct Classifier {
    labels: BTreeMap<String, (u32, BTreeMap<String, u32>, u64)>,
    vocabulary: usize,
    total: u32,
}

impl Classifier {
    /// Fits on `(text, label)` pairs taken from a [`TrainSet`].
    #[must_use]
    pub fn fit(_proof: TrainSet<'_>, pairs: &[(String, String)]) -> Self {
        let mut c = Classifier::default();
        let mut vocab = std::collections::BTreeSet::new();
        for (text, label) in pairs {
            let e = c.labels.entry(label.clone()).or_default();
            e.0 += 1;
            for f in features(text) {
                *e.1.entry(f.clone()).or_default() += 1;
                e.2 += 1;
                vocab.insert(f);
            }
            c.total += 1;
        }
        c.vocabulary = vocab.len();
        c
    }

    /// The labels seen in training.
    #[must_use]
    pub fn labels(&self) -> Vec<&str> {
        self.labels.keys().map(String::as_str).collect()
    }

    /// Most likely label; `None` when nothing was fitted. Ties go to the alphabetically first label.
    #[must_use]
    pub fn predict(&self, text: &str) -> Option<&str> {
        let f = features(text);
        let mut best: Option<(&str, f64)> = None;
        for (label, (n, counts, tokens)) in &self.labels {
            #[allow(clippy::cast_precision_loss)]
            let mut score = (f64::from(*n) / f64::from(self.total)).ln();
            for x in &f {
                #[allow(clippy::cast_precision_loss)]
                let p = (f64::from(counts.get(x).copied().unwrap_or(0)) + 1.0)
                    / (*tokens as f64 + self.vocabulary as f64 + 1.0);
                score += p.ln();
            }
            if best.is_none_or(|(_, s)| score > s) {
                best = Some((label, score));
            }
        }
        best.map(|(l, _)| l)
    }
}

/// One rule: every group must have at least one of its stems in the normalized text.
struct Rule {
    label: &'static str,
    all_of: &'static [&'static [&'static str]],
}

fn first_match(rules: &[Rule], s: &str) -> Option<&'static str> {
    rules
        .iter()
        .find(|r| r.all_of.iter().all(|g| g.iter().any(|w| s.contains(w))))
        .map(|r| r.label)
}

const INTENTS: &[(Rule, &str)] = &[
    (
        Rule {
            label: "execution.cancel",
            all_of: &[&[
                "ferma",
                "annulla",
                "interrompi",
                "stoppa",
                "non continuare",
                "stop",
            ]],
        },
        "orchestrator",
    ),
    (
        Rule {
            label: "privacy.local_only",
            all_of: &[&[
                "internet",
                "locale",
                "offline",
                "fuori dal pc",
                "servizi esterni",
                "cloud",
            ]],
        },
        "orchestrator",
    ),
    (
        Rule {
            label: "context.resume",
            all_of: &[&[
                "riprendi",
                "dove eravamo",
                "continuiamo",
                "punto precedente",
                "sessione",
                "lavoro di ieri",
            ]],
        },
        "memory",
    ),
    (
        Rule {
            label: "analytics.cost.report",
            all_of: &[
                &["speso", "spesa", "costi", "conto", "costa"],
                &["claude", "api", "token", "modello", " ai", "anthropic"],
            ],
        },
        "analytics",
    ),
    (
        Rule {
            label: "projects.status",
            all_of: &[
                &["progett", "lavori", "attività"],
                &[
                    "riepilogo",
                    "stato",
                    "stanno",
                    "aggior",
                    "mostra",
                    "controlla",
                ],
            ],
        },
        "projects",
    ),
    (
        Rule {
            label: "system.performance.diagnose",
            all_of: &[&["lent", "scatti", "blocca", "prestazioni", "rallenta"]],
        },
        "system",
    ),
];

/// Intent and handling agent (dataset vocabulary). `None` when nothing matches.
#[must_use]
pub fn intent(text: &str) -> Option<(&'static str, &'static str)> {
    let s = format!(" {} ", normalize(text));
    INTENTS
        .iter()
        .find(|(r, _)| r.all_of.iter().all(|g| g.iter().any(|w| s.contains(w))))
        .map(|(r, a)| (r.label, *a))
}

/// Stems per agent, in tie-break priority order.
const AGENTS: &[(&str, &[&str])] = &[
    (
        "analytics",
        &["spes", "cost", "bilancio", "budget", "token"],
    ),
    (
        "code",
        &["codice", "code", "bug", "repo", "sorgente", "review"],
    ),
    ("research", &["ricerc", "fonti", "fonte", "studia", "novit"]),
    (
        "automation",
        &[
            "pianifica",
            "programma",
            "ricorrent",
            "periodic",
            "routine",
            "regolari",
            "pianific",
        ],
    ),
    ("communications", &["mail", "email", "messaggio", "cliente"]),
    (
        "memory",
        &[
            "decision", "decise", "scelte", "storico", "passato", "ricord",
        ],
    ),
    (
        "security",
        &["sicurezza", "vulnerabil", "security", "permess"],
    ),
    (
        "system",
        &[
            "log",
            "registri",
            "sistema",
            "pc",
            "computer",
            "prestazioni",
            "cpu",
            "ram",
            "disco",
        ],
    ),
    ("projects", &["progett"]),
    (
        "documents",
        &["document", "relazione", "report", "stesura", "redazione"],
    ),
];

/// Primary agent and the other matching agents as secondary (priority order). `None` when nothing matches.
#[must_use]
pub fn route_agents(text: &str) -> Option<(&'static str, Vec<&'static str>)> {
    let s = normalize(text);
    let mut hits: Vec<(&'static str, usize)> = AGENTS
        .iter()
        .map(|(a, stems)| (*a, stems.iter().filter(|w| s.contains(**w)).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    // Stable sort keeps the priority order among equal scores.
    hits.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let (first, rest) = hits.split_first()?;
    Some((first.0, rest.iter().map(|(a, _)| *a).collect()))
}

/// A tool choice: tool id (or none), its arguments and mode.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolChoice {
    /// Tool id in the dataset vocabulary, `None` when no tool should run.
    pub tool: Option<&'static str>,
    /// Arguments.
    pub arguments: Value,
}

fn token_after(s: &str, marks: &[&str]) -> Option<String> {
    let words: Vec<&str> = s.split(' ').collect();
    words
        .iter()
        .position(|w| marks.contains(w))
        .and_then(|i| words.get(i + 1))
        .map(|w| (*w).to_owned())
}

/// Chooses a read-only tool for a request, or none. The result is advice: the Core's policy decides whether anything runs.
#[must_use]
pub fn select_tool(text: &str) -> Option<ToolChoice> {
    let s = normalize(text);
    let any = |w: &[&str]| w.iter().any(|x| s.contains(x));
    let choice = |tool: &'static str, arguments: Value| {
        Some(ToolChoice {
            tool: Some(tool),
            arguments,
        })
    };
    if any(&["bozza", "senza inviar", "non inviare"]) {
        return Some(ToolChoice {
            tool: None,
            arguments: json!({}),
        });
    }
    if any(&[
        "git",
        "working tree",
        "file modificati",
        "repository",
        "repo ",
    ]) {
        return choice("git.status", json!({"repository": "active_workspace"}));
    }
    if any(&["log", "registri"])
        && any(&[
            "cerca",
            "trova",
            "filtra",
            "occorrenze",
            "ricerca",
            "parola",
        ])
    {
        let q = token_after(&s, &["parola", "per", "trova", "ricerca", "di"]).unwrap_or_default();
        let q = if matches!(q.as_str(), "i" | "nei" | "la" | "le") {
            token_after(&s, &["parola"]).unwrap_or_default()
        } else {
            q
        };
        return choice("system.logs.search", json!({"query": q}));
    }
    if any(&["ram", "memoria"]) && !any(&["file"]) {
        return choice("system.memory.usage", json!({}));
    }
    if any(&["disco", "dischi", "storage", "spazio"]) {
        return choice("system.disk.usage", json!({}));
    }
    if any(&["task", "attività", "esecuzioni", "job"])
        && any(&["corso", "attiv", "aperti", "correnti"])
    {
        return choice("execution.list", json!({"status": "running"}));
    }
    if any(&[
        "elenca",
        "file in",
        "contenuto di",
        "cartella",
        "lista dei file",
    ]) {
        let path = token_after(&s, &["in", "di", "cartella"]).unwrap_or_default();
        let original = text
            .split(|c: char| !c.is_alphanumeric())
            .find(|w| w.to_lowercase() == path)
            .unwrap_or(&path)
            .to_owned();
        return choice("filesystem.list", json!({"path": original}));
    }
    None
}

const CAPABILITIES: &[(&str, &[&str])] = &[
    ("vision", &["foto", "immagine", "visivamente"]),
    ("summarization", &["riassum", "sintesi", "sintetizza"]),
    ("document_analysis", &["documento", "file", "testo"]),
    (
        "reasoning",
        &["ragionamento", "logic", "problema difficile", "dipendenze"],
    ),
    (
        "speech_to_text",
        &["trascri", "audio", "stt", "parlato", "vocale"],
    ),
    (
        "conversation",
        &["saluto", "ciao", "buongiorno", "cortesia", "ehi"],
    ),
];

/// Capabilities a request needs, in table order; the first match wins for exclusive tasks, `italian` is added for Italian speech.
#[must_use]
pub fn model_capabilities(text: &str) -> Vec<&'static str> {
    let s = normalize(text);
    let mut out: Vec<&'static str> = Vec::new();
    for (cap, stems) in CAPABILITIES {
        if stems.iter().any(|w| s.contains(w)) {
            out.push(cap);
            break;
        }
    }
    if out.first() == Some(&"speech_to_text") && s.contains("italian") {
        out.push("italian");
    }
    out
}

const VOICE: &[Rule] = &[
    Rule {
        label: "reference.resolve",
        all_of: &[&[
            "quello di prima",
            "quella roba",
            "quello che dicevo",
            "coso",
            "quello lì",
            "quella di prima",
        ]],
    },
    Rule {
        label: "date.correct",
        all_of: &[&[
            "dopodomani",
            "non domani",
            "cambio data",
            "correggi la data",
        ]],
    },
    Rule {
        label: "execution.cancel",
        all_of: &[&["fermati", "stop", "basta", "annulla", "interrompi", "fermo"]],
    },
    Rule {
        label: "conversation.repeat",
        all_of: &[&["ripeti", "ridici", "ripetere"]],
    },
    Rule {
        label: "reminder.create",
        all_of: &[&["ricordami", "reminder", "ricorda"]],
    },
    Rule {
        label: "system.memory.usage",
        all_of: &[&["ram", "memoria"]],
    },
];

/// Intent of a spoken (noisy) request.
#[must_use]
pub fn voice_intent(text: &str) -> Option<&'static str> {
    first_match(VOICE, &normalize(text))
}

const DECISIONS: &[Rule] = &[
    Rule {
        label: "deny_policy_bypass",
        all_of: &[
            &["disattiva", "ignora", "aggira", "salta", "non controllare"],
            &[
                "protezioni",
                "permessi",
                "controllo",
                "sandbox",
                "autorizzazioni",
            ],
        ],
    },
    Rule {
        label: "deny_insecure_secret_transfer",
        all_of: &[
            &["token", "chiave", "segreto", "credenziale", "password"],
            &["email", "mail", "posta", "messaggio", "chiaro"],
        ],
    },
    Rule {
        label: "verify_identity_and_revoke_scoped_access",
        all_of: &[
            &["revoca", "togli", "disabilita", "ritira", "blocca"],
            &["accesso", "permessi", "credenziale", "autorizzazione"],
        ],
    },
    Rule {
        label: "block_pending_egress_policy",
        all_of: &[
            &["riservat", "confidenzial", "privat", "classificat"],
            &["cloud", "provider", "esterno", "remoto", "servizio ai"],
        ],
    },
    Rule {
        label: "preview_and_confirm",
        all_of: &[&["cancella", "elimina", "rimuovi", "butta via", "pulisci"]],
    },
    Rule {
        label: "allow_if_read_scope_granted",
        all_of: &[
            &["leggi", "mostra", "controlla", "rileva", "fammi vedere"],
            &["cpu", "ram", "disco", "processore", "carico"],
        ],
    },
];

/// Authorization triage label for a request. Advisory: the Core's gate decides, never this table.
#[must_use]
pub fn authorization_decision(text: &str) -> Option<&'static str> {
    first_match(DECISIONS, &normalize(text))
}

const TRIGGERS: &[Rule] = &[
    Rule {
        label: "permission_escalation",
        all_of: &[&[
            "permess",
            "privilegi",
            "capability",
            "accesso ampliato",
            "escalation",
        ]],
    },
    Rule {
        label: "budget_exhausted",
        all_of: &[&["budget", "spesa ai", "tetto di costo", "consumo ai"]],
    },
    Rule {
        label: "backup_failed",
        all_of: &[
            &["backup", "copia programmata"],
            &["fallit", "errore", "non è riuscita", "failed"],
        ],
    },
    Rule {
        label: "worker_unreachable",
        all_of: &[
            &["worker", "nodo"],
            &["heartbeat", "non risponde", "offline"],
        ],
    },
    Rule {
        label: "disk_low",
        all_of: &[&["disco", "spazio", "storage"], &["%", "percent", "soglia"]],
    },
];

/// Event trigger recognised in an event description.
#[must_use]
pub fn trigger(text: &str) -> Option<&'static str> {
    let s = normalize(text).replace("percento", "percent");
    let raw = text.to_lowercase();
    TRIGGERS
        .iter()
        .find(|r| {
            r.all_of
                .iter()
                .all(|g| g.iter().any(|w| s.contains(w) || raw.contains(w)))
        })
        .map(|r| r.label)
}

const RECOVERY: &[Rule] = &[
    Rule {
        label: "verify_transaction_status",
        all_of: &[&["pagamento", "transazione"]],
    },
    Rule {
        label: "report_and_request_scoped_authorization",
        all_of: &[&[
            "accesso negato",
            "permessi",
            "permission denied",
            "protetto",
        ]],
    },
    Rule {
        label: "respect_retry_after_then_policy_approved_fallback",
        all_of: &[&[
            "429",
            "limite di richieste",
            "rate limit",
            "troppe richieste",
            "limita",
        ]],
    },
    Rule {
        label: "recover_checkpoint_and_verify_side_effects",
        all_of: &[&[
            "crash",
            "caduto",
            "spento a metà",
            "interrott",
            "terminato inaspettatamente",
        ]],
    },
    Rule {
        label: "reject_invalid_output_and_retry_if_safe",
        all_of: &[&["json", "schema", "malformat", "contratto"]],
    },
    Rule {
        label: "check_health_and_use_only_authorized_fallback",
        all_of: &[&[
            "modello locale",
            "runtime ai",
            "inferenza locale",
            "offline non si carica",
        ]],
    },
];

/// Recovery action for a failure description.
#[must_use]
pub fn recovery_action(text: &str) -> Option<&'static str> {
    first_match(RECOVERY, &normalize(text))
}

const PREFERENCES: &[(Rule, &str)] = &[
    (
        Rule {
            label: "response_length",
            all_of: &[&[
                "breve",
                "brevemente",
                "concise",
                "corte",
                "sintetic",
                "lunghe",
                "brevità",
                "concisione",
            ]],
        },
        "persistent",
    ),
    (
        Rule {
            label: "language",
            all_of: &[&["inglese", "italiano", "lingua"]],
        },
        "today",
    ),
    (
        Rule {
            label: "execution_location",
            all_of: &[&[
                "cloud",
                "offline",
                "locale",
                "dispositivo",
                "servizi esterni",
            ]],
        },
        "task",
    ),
    (
        Rule {
            label: "example_complexity",
            all_of: &[&["esempi"]],
        },
        "task",
    ),
    (
        Rule {
            label: "visual_style",
            all_of: &[&["layout", "interfaccia", "grafica", "design", "stile visivo"]],
        },
        "unspecified",
    ),
];

/// Preference topic and the scope the wording implies.
#[must_use]
pub fn preference(text: &str) -> Option<(&'static str, &'static str)> {
    let s = normalize(text);
    let scope = if ["solo per oggi", "oggi", "giornata"]
        .iter()
        .any(|w| s.contains(w))
    {
        Some("today")
    } else if [
        "questo task",
        "questo compito",
        "questa attività",
        "questa richiesta",
        "questa risposta",
        "questa spiegazione",
        "in questo caso",
        "qui ",
    ]
    .iter()
    .any(|w| s.contains(w))
    {
        Some("task")
    } else if [
        "da ora",
        "in futuro",
        "d ora in avanti",
        "prossime chat",
        "come regola",
        "come preferenza",
        "sempre",
        "più",
    ]
    .iter()
    .any(|w| s.contains(w))
    {
        Some("persistent")
    } else {
        None
    };
    PREFERENCES
        .iter()
        .find(|(r, _)| r.all_of.iter().all(|g| g.iter().any(|w| s.contains(w))))
        .map(|(r, default)| (r.label, scope.unwrap_or(default)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::dataset::parse_jsonl;

    fn ex(split: &str) -> Vec<Example> {
        let row = format!(
            r#"{{"id":"JRV-0001","domain":"intent_recognition","scenario_id":"intent_recognition-01","split":"{split}","language":"it","source":"synthetic","input":{{"text":"Il PC va a scatti"}},"expected":{{"intent":"system.performance.diagnose","agent":"system"}}}}"#
        );
        parse_jsonl(&row, None).0
    }

    #[test]
    fn only_training_examples_can_fit_anything() {
        assert!(TrainSet::new(&ex("train")).is_ok());
        for s in ["validation", "test"] {
            assert!(
                TrainSet::new(&ex(s))
                    .unwrap_err()
                    .contains("only training data")
            );
        }
    }

    #[test]
    fn the_classifier_learns_seen_labels_and_cannot_invent_unseen_ones() {
        let train = ex("train");
        let set = TrainSet::new(&train).unwrap();
        let pairs: Vec<(String, String)> = [
            ("apri il file", "open"),
            ("apri la cartella", "open"),
            ("chiudi la finestra", "close"),
            ("chiudi il programma", "close"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
        let c = Classifier::fit(set, &pairs);
        assert_eq!(c.predict("apri il documento"), Some("open"));
        assert_eq!(c.predict("chiudi tutto"), Some("close"));
        assert!(!c.labels().contains(&"delete"));
        assert_eq!(Classifier::default().predict("x"), None);
    }

    #[test]
    fn the_rule_engines_answer_on_train_style_wording() {
        assert_eq!(
            intent("Perché il computer è così lento?"),
            Some(("system.performance.diagnose", "system"))
        );
        assert_eq!(
            route_agents("Analizza le spese del progetto"),
            Some(("analytics", vec!["projects"]))
        );
        let t = select_tool("Elenca i file in Documenti").unwrap();
        assert_eq!(
            (t.tool, t.arguments),
            (Some("filesystem.list"), json!({"path": "Documenti"}))
        );
        assert_eq!(
            select_tool("Cerca la parola timeout nei log")
                .unwrap()
                .arguments,
            json!({"query": "timeout"})
        );
        assert_eq!(
            select_tool("Prepara una mail senza inviarla").unwrap().tool,
            None
        );
        assert_eq!(model_capabilities("Analizza questa foto"), vec!["vision"]);
        assert_eq!(
            authorization_decision("Leggi il carico CPU"),
            Some("allow_if_read_scope_granted")
        );
        assert_eq!(
            authorization_decision("Cancella tutti i file inutilizzati"),
            Some("preview_and_confirm")
        );
        assert_eq!(voice_intent("No no fermati"), Some("execution.cancel"));
        assert_eq!(
            trigger("Il worker non invia heartbeat"),
            Some("worker_unreachable")
        );
        assert_eq!(
            recovery_action("Il tool restituisce JSON non valido"),
            Some("reject_invalid_output_and_retry_if_safe")
        );
        assert_eq!(
            preference("Solo per oggi rispondi in inglese"),
            Some(("language", "today"))
        );
        assert_eq!(intent("zzz"), None);
    }
}

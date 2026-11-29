# Kov Phase Artifacts Reference

All phase submissions wrap a typed payload inside a `PhaseArtifactEnvelope`:
```json
{
  "schema_version": "1.0",
  "task_id": "TASK-402",
  "contract_revision": 1,
  "phase": "analyze",
  "artifact_refs": [],
  "actor": "host-agent",
  "created_at": "2026-11-29T13:00:00Z",
  "payload": {}
}
```

Required fields by phase:
- `intake`: `intent`, `repository_id`, `base_commit`, `target_branch`, `constraints`
- `analyze`: `candidate_requirements` (`id`, `text`, `mandatory`), `assumptions`, `open_questions` (`id`, `question`, `blocking`, `resolved`), `risk_classification`, `out_of_scope`
- `research`: `sources` (`kind`, `location`, `version_or_commit`, `summary`), `observations`, `alternatives`, `uncertainty`, `impact_areas`
- `plan`: `design_choices`, `rationale`, `interfaces`, `migration_concerns`, `milestones`, `obligation_matrix` (`obligation_id`, `checks`), `rollback_considerations`
- `critique`: `findings` (`id`, `severity`, `affected_ids`, `evidence`, `disposition`, `blocking`), `reviewer_provenance`
- `feedback`: `decision_id`, `original_question`, `response`, `provenance`, `affected_ids`, `unresolved`

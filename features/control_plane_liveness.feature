Feature: Control plane liveness
  The control plane exposes a deep health endpoint that checks
  SurrealDB connectivity, NATS connectivity, and agent pool status.

  Scenario: Health endpoint returns ok when all dependencies are up
    Given a running control plane server
    When I GET /api/health
    Then the response is 200 OK
    And the response body contains { "status": "ok" }
    And checks.surrealdb.status is "up"
    And checks.agent_pool contains task counters

  Scenario: Health endpoint reports degraded when a dependency is down
    Given a running control plane server
    And SurrealDB is unreachable
    When I GET /api/health
    Then the response is 503 Service Unavailable
    And the response body contains { "status": "degraded" }

  Scenario: Health endpoint reports NATS not configured
    Given a running control plane server without NATS
    When I GET /api/health
    Then checks.nats.status is "not_configured"

Feature: Control plane liveness
  The control plane exposes a health endpoint for readiness probes.

  Scenario: Health endpoint returns ok
    Given a running control plane server
    When I GET /api/health
    Then the response is 200 OK
    And the response body is { "status": "ok" }

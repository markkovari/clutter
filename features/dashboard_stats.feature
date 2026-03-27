Feature: Dashboard stats
  The control plane exposes an aggregate stats endpoint for the dashboard.

  Background:
    Given the control plane is running

  Scenario: Fresh instance has zero counts
    When I GET /api/stats
    Then the response contains tasks_total=0, events_total=0, knowledge_total=0

  Scenario: Stats reflect task lifecycle
    Given two tasks are created
    And one task is completed
    When I GET /api/stats
    Then tasks_total is 2
    And tasks_open is 1
    And tasks_done is 1

  Scenario: Stats include failure count
    Given a failed event exists within the last 24 hours
    When I GET /api/stats
    Then failures_24h is at least 1

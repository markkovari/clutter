Feature: Event history
  Pipeline events from agents are stored and queryable by agent, task, or failure status.

  Background:
    Given the control plane is running

  Scenario: A fresh store has no events or failures
    Given an empty event store
    When I GET /api/events
    Then the response is an empty array
    When I GET /api/events/failures
    Then the response is an empty array

  Scenario: Store returns only events for the requested agent
    Given a "build" success event for agent "agent-alpha"
    And a "test" failed event for agent "agent-beta" with error "flaky"
    When I query the store for agent-alpha's events
    Then I receive exactly 1 event with stage "build"
    When I query the store for agent-beta's events
    Then I receive exactly 1 event with status "failed" and error "flaky"

  Scenario: HTTP agent filter returns only matching events
    Given events stored for "agent-x" (stage "clone") and "agent-y" (stage "deploy")
    When I GET /api/events?agent=agent-x
    Then the response contains exactly 1 event with agent_id "agent-x" and stage "clone"

  Scenario: Failures endpoint excludes successful events
    Given one successful event with stage "build"
    And one failed event with stage "test" and error "OOM"
    When I GET /api/events/failures
    Then the response contains exactly 1 event with stage "test" and error "OOM"
    And the successful "build" event is not included

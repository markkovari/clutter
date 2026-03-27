Feature: Knowledge base
  Agents read from and write to a shared knowledge store so learnings from
  one task improve future tasks.

  Background:
    Given the control plane is running with an empty knowledge store

  Scenario: Keyword search returns an array
    Given the knowledge store is empty
    When I GET /api/knowledge/search?q=CSRF
    Then the response is 200 OK
    And the response body is a JSON array

  Scenario: Search respects the limit parameter
    Given 5 knowledge chunks all containing the word "token"
    When I search for "token" with limit=3
    Then the response contains exactly 3 chunks

  Scenario: An agent can write a knowledge chunk via the API
    Given an empty knowledge store
    When I POST /api/knowledge with:
      | content | "Always run db.migrate() before deploying" |
      | source  | "task-99"                                  |
      | tags    | ["database", "deployment", "lesson"]       |
    Then the response is 201 Created
    And GET /api/knowledge returns an array containing a chunk with source "task-99"
    And the chunk content contains "db.migrate"

  Scenario: Tag filter returns only chunks with the requested tag
    Given a knowledge chunk with tags ["auth", "security"] and source "task-auth-1"
    And a knowledge chunk with tags ["deployment", "helm"] and source "task-deploy-1"
    When I GET /api/knowledge?tag=auth
    Then the response contains exactly 1 chunk
    And the chunk has source "task-auth-1"
    When I GET /api/knowledge?tag=deployment
    Then the response contains exactly 1 chunk
    And the chunk has source "task-deploy-1"

  Scenario: A chunk written via POST is found by keyword search
    Given a knowledge chunk written via POST containing the word "SurrealDB" with source "task-store-fix"
    When I GET /api/knowledge/search?q=SurrealDB
    Then the response contains the chunk with source "task-store-fix"
    When I GET /api/knowledge/search?q=completely-unrelated-xyz
    Then the response is an empty array

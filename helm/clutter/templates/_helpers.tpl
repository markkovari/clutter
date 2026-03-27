{{/*
Expand the name of the chart.
*/}}
{{- define "clutter.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
*/}}
{{- define "clutter.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Chart label
*/}}
{{- define "clutter.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "clutter.labels" -}}
helm.sh/chart: {{ include "clutter.chart" . }}
{{ include "clutter.selectorLabels" . }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels
*/}}
{{- define "clutter.selectorLabels" -}}
app.kubernetes.io/name: {{ include "clutter.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
Service account name
*/}}
{{- define "clutter.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "clutter.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
NATS URL — uses subchart service name when enabled, otherwise a user-supplied URL.
*/}}
{{- define "clutter.natsUrl" -}}
{{- if .Values.nats.enabled }}
{{- printf "nats://%s-nats:4222" .Release.Name }}
{{- else }}
{{- required "nats.externalUrl is required when nats.enabled is false" .Values.nats.externalUrl }}
{{- end }}
{{- end }}

{{/*
SurrealDB URL — uses in-cluster service when enabled.
*/}}
{{- define "clutter.surrealUrl" -}}
{{- if .Values.surrealdb.enabled }}
{{- printf "ws://%s-surrealdb:8000" (include "clutter.fullname" .) }}
{{- else }}
{{- required "surrealdb.externalUrl is required when surrealdb.enabled is false" .Values.surrealdb.externalUrl }}
{{- end }}
{{- end }}

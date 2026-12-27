// version
export { GATEWAY_SCHEMA_VERSION, schemaVersionV1, schemaVersionToString, schemaVersionFromString } from "./version.js";
export type { SchemaVersion } from "./version.js";

// cursor
export { streamCursor, pageCursorFirst } from "./cursor.js";
export type { StreamCursor, PageCursor } from "./cursor.js";

// envelope
export { entityRefIssue, entityRefRun, entityRefTerminal } from "./envelope.js";
export type { EntityKind, EntityRef, GatewayEnvelope } from "./envelope.js";

// snapshot
export type { GatewayHealth, GatewayMetrics, ProviderObservation, ProjectSummary, SnapshotEventKind, SnapshotEventSummary, DashboardSnapshot } from "./snapshot.js";

// task_graph
export type { TaskGraphNodeKind, TaskGraphStateCategory, TaskGraphNode, TaskGraphNodeRuntimeOverlay, TaskGraphSnapshot } from "./task_graph.js";
export type {
  RuntimeBadgeKind,
  TaskGraphRuntimeOverlay,
  TaskGraphUpdatePayload,
  TaskGraphCreatePayload,
  TaskGraphDependencyPayload,
  TaskGraphCommentPayload,
  TaskGraphMutationResult,
} from "./task_graph_runtime.js";

// memory graph
export type {
  MemoryBundleList,
  MemoryBundleSummary,
  MemoryCommunityList,
  MemoryCompletedTask,
  MemoryCompletedTaskPage,
  MemoryCompletedTaskSource,
  MemoryConceptDetail,
  MemoryFrontmatterView,
  MemoryGraphCitation,
  MemoryGraphCommunity,
  MemoryGraphEdge,
  MemoryGraphEdgeKind,
  MemoryGraphFreshness,
  MemoryGraphLink,
  MemoryGraphNode,
  MemoryGraphNodeKind,
  MemoryGraphNodeMetrics,
  MemoryGraphSnapshot,
  MemoryGraphSnapshotMetrics,
  MemoryGraphSourceRef,
  MemoryGraphUpdatedEvent,
  MemoryGraphVisibility,
  MemorySearchResponse,
  MemorySearchResult,
  MemoryTaskPullRequest,
} from "./memory_graph.js";

// code graph
export type {
  CodeDiagnostic,
  CodeDiffBlastRadiusEntry,
  CodeDiffBlastRadius,
  CodeDiffConnectionScope,
  CodeDiffCountByConfidence,
  CodeDiffCountByKind,
  CodeDiffEdge,
  CodeDiffEdgeSide,
  CodeDiffEdgeStatus,
  CodeDiffModuleConnection,
  CodeDiffModuleConnectionSide,
  CodeDiffOverlay,
  CodeDiffSymbol,
  CodeDiffSymbolSide,
  CodeDiffSymbolStatus,
  CodeEdgeSummary,
  CodeFileOutline,
  CodeGraphAggregate,
  CodeGraphCommunity,
  CodeGraphConfidence,
  CodeGraphEdge,
  CodeGraphFreshness,
  CodeGraphMode,
  CodeGraphNode,
  CodeGraphNodeKind,
  CodeGraphNodeMetrics,
  CodeGraphSnapshot,
  CodeGraphTruncation,
  CodeGraphUpdatedEvent,
  CodeIndexReport,
  CodeOutlineSymbol,
  CodeRepoList,
  CodeRepoSummary,
  CodeSourceSnippet,
  CodeSpan,
  CodeSymbolDetail,
  CodeSymbolProvenance,
} from "./code_graph.js";

// run
export type {
  RunStatus,
  ReleaseReason,
  RunPhase,
  RunStreamLiveness,
  RunProgress,
  RunLivenessEnvelope,
  HarnessSchedulerDisagreement,
  RunDiagnostics,
  SafeActions,
  RunLifecycleState,
  RunAction,
  RunDetail,
  RunOperatorSnapshot,
  RunRepositorySnapshot,
  RunParentSnapshot,
  RunLeaseSnapshot,
  RunRepairSnapshot,
  RunMemorySnapshot,
  RunContainmentSnapshot,
  RunProviderSnapshot,
  RunVerificationSnapshot,
  RunCleanupSnapshot,
  RunEventPage,
  RunEvent,
  FileChangeKind,
  ChangedFileEntry,
  DiffLine,
  DiffHunk,
  FileDiffPage,
  ExecutionProfile,
  IssueUsage,
  IssueWait,
  ServiceTier,
} from "./run.js";

// terminal
export type { TerminalFrameKind, TerminalEncoding, TerminalFrame, TerminalSnapshot, TerminalSession, TerminalLogAssociation } from "./terminal.js";

// timeline
export type {
  TimelineEntryKind,
  TimelineEntityRef,
  TokenDelta,
  RunStateEvidence,
  TimelineEntry,
  RunTimeline,
  TerminalSearchMatch,
  TerminalSearchResult,
  TerminalJumpResult,
  RunLogEntry,
  RunLogPage,
} from "./timeline.js";

// approval
export type {
  ApprovalKind,
  ApprovalStatus,
  ApprovalActor,
  ApprovalTargetContext,
  ApprovalRiskLevel,
  ApprovalRiskSummary,
  ApprovalRequest,
  OperatorInteraction,
  OperatorOption,
  OperatorQuestion,
  OperatorQuestionAnswer,
  ActionStatus,
  ActionReceiptStatus,
  ExpectedFollowup,
  PermissionResult,
  ActionReceipt,
} from "./approval.js";

// planning
export type { PlanningArtifactKind, PlanningArtifact, PlanningSessionStatus, PlanningSessionSummary } from "./planning.js";

// capability
export type { AuthMode, TransportCapability, FeatureCapability, GatewayCapabilities, HarnessCapability, HarnessProfileCapability, HarnessOperationCapability, HarnessRunCapability } from "./capability.js";
export { authStateFromError } from "./auth.js";
export type { AuthState, AuthErrorCode } from "./auth.js";

// action
export type { ActionKind, ActionTarget, ActionDispatch } from "./action.js";

// transport
export type { TransportProfile, TransportRecommendation } from "./transport.js";

// profile
export type {
  ConnectionProfile,
  ConnectionProfileBase,
  ConnectionProfileKind,
  LocalDaemonProfile,
  SupervisedLocalDaemonProfile,
  EmbeddedHostProfile,
  ExternalGatewayProfile,
  HostedGatewayProfile,
} from "./profile.js";
export {
  defaultProfiles,
  createProfile,
} from "./profile.js";

// model configuration
export type {
  CredentialStorage,
  ModelConfigurationProfile,
  ModelCredentialMode,
  ModelHarnessKind,
  ModelProfileOwner,
  SubscriptionCredentialAuthMethod,
  SubscriptionCredentialBootstrap,
} from "./model_config.js";
export {
  credentialReferencePrefix,
  createModelProfile,
  defaultModelProfiles,
  redactCredentialRef,
  validateModelProfileCredentials,
  validateStoredCredentialRef,
  validateSubscriptionCredential,
} from "./model_config.js";

// validation
export {
  isValidSchemaVersion,
  assertCompatibleSchemaVersion,
  isValidGatewayEnvelope,
  assertValidGatewayEnvelope,
  validateEnvelopeBatch,
  assertValidEnvelopeBatch,
  parseGatewayEnvelope,
  getGatewaySchemaVersion,
} from "./validation.js";
export type {
  ValidationStatus,
  ValidationCommand,
  ValidationEvidenceItem,
  RunValidationSummary,
} from "./validation.js";

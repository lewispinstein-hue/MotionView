import type {
  PlanMotionTemplates,
  PlanWaypoint,
  PlanWaypointIndicatorIcon,
  PlanWaypointMotion,
} from "../state/models";
import { isWaypointIndicatorIcon } from "./planningIndicators";
import { createPlanMotionId } from "./planningState";
import { isBoomerangWaypoint } from "./planningSegments";
import { planningMotionsForLibrary, supportsPlanningMotion } from "./planningTemplateCapabilities";
import type { PlanningTemplateLibrary } from "./planningTemplatePresets";
import { normalizePlanningMotionTimeout } from "./planningMotionTimeouts";

export const MAX_WAYPOINT_MOTIONS = 2;
const PREVIOUS_BOOMERANG_DEFAULT =
  "moveToPose(${x}, ${y}, ${theta}, 4000, {.lead = ${lead}});";
const DEFAULT_BOOMERANG_TEMPLATE =
  "moveToPose(${x}, ${y}, ${theta}, 4000, {.forwards = ${forwards}, .lead = ${lead}, .maxSpeed = ${speed}});";
export const PLANNING_MOTION_TYPES = [
  { type: "forward", name: "Straight" },
  { type: "rotate", name: "Turn" },
  { type: "swing", name: "Swing" },
  { type: "boomerang", name: "Boomerang" },
] as const;

export function getWaypointMotionGroup(
  type: PlanWaypointIndicatorIcon,
): "turn" | "movement" {
  return type === "rotate" || type === "swing" ? "turn" : "movement";
}

export function createDefaultMotionTemplates(
  forward: string,
): PlanMotionTemplates {
  return {
    forward,
    rotate: "turnToHeading(${theta});",
    swing: "swingToHeading(${theta});",
    boomerang: DEFAULT_BOOMERANG_TEMPLATE,
  };
}

export function normalizeMotionTemplates(
  value: unknown,
  fallback: Readonly<PlanMotionTemplates>,
  restorePreviousDefaults = false,
): PlanMotionTemplates {
  const source =
    value && typeof value === "object"
      ? (value as Record<string, unknown>)
      : {};
  const result = { ...fallback };
  for (const { type } of PLANNING_MOTION_TYPES) {
    if (typeof source[type] === "string") result[type] = source[type];
  }
  // Repair only our exact previous default during document restore. Explicit
  // editor input and per-motion overrides remain opaque, even if identical.
  if (
    restorePreviousDefaults &&
    result.boomerang === PREVIOUS_BOOMERANG_DEFAULT
  )
    result.boomerang = DEFAULT_BOOMERANG_TEMPLATE;
  return result;
}

/** Retains order and empty overrides, with at most one motion from each group. */
export function normalizeWaypointMotions(value: unknown): PlanWaypointMotion[] {
  const motions: PlanWaypointMotion[] = [];
  const ids = new Set<string>();
  const groups = new Set<ReturnType<typeof getWaypointMotionGroup>>();
  for (const raw of Array.isArray(value) ? value : []) {
    if (!raw || typeof raw !== "object" || !isWaypointIndicatorIcon(raw.type))
      continue;
    const group = getWaypointMotionGroup(raw.type);
    if (groups.has(group)) continue;
    let id = typeof raw.id === "string" ? raw.id.trim() : "";
    if (!id || ids.has(id)) id = createPlanMotionId();
    ids.add(id);
    groups.add(group);
    const motion: PlanWaypointMotion = { id, type: raw.type };
    const timeoutMs = normalizePlanningMotionTimeout(raw.timeoutMs);
    if (timeoutMs !== undefined) motion.timeoutMs = timeoutMs;
    if (raw.type === "swing")
      motion.lockedDriveSide =
        raw.lockedDriveSide === "right" ? "right" : "left";
    if (typeof raw.overrideCode === "string")
      motion.overrideCode = raw.overrideCode;
    motions.push(motion);
    if (motions.length === MAX_WAYPOINT_MOTIONS) break;
  }
  return motions.length
    ? motions
    : [{ id: createPlanMotionId(), type: "forward" }];
}

export function getMotionCode(
  motion: Readonly<PlanWaypointMotion>,
  templates: Readonly<PlanMotionTemplates>,
): string {
  return Object.prototype.hasOwnProperty.call(motion, "overrideCode")
    ? (motion.overrideCode ?? "")
    : templates[motion.type];
}

/** Legacy code is one intact motion, never inferred from its visual-only tags. */
export function waypointMotionsForEditing(
  point: Readonly<PlanWaypoint>,
): PlanWaypointMotion[] {
  if (Array.isArray(point.motions))
    return normalizeWaypointMotions(point.motions);
  const motion: PlanWaypointMotion = {
    id: createPlanMotionId(),
    type: isBoomerangWaypoint(point) ? "boomerang" : "forward",
  };
  if (Object.prototype.hasOwnProperty.call(point, "overrideCode")) {
    motion.overrideCode = point.overrideCode ?? "";
  }
  return [motion];
}

export function getWaypointCode(
  point: Readonly<PlanWaypoint>,
  templates: Readonly<PlanMotionTemplates>,
  library: PlanningTemplateLibrary = "custom",
): string {
  if (Array.isArray(point.motions)) {
    return planningMotionsForLibrary(point.motions, library)
      .map((motion) => getMotionCode(motion, templates))
      .join("\n");
  }
  if (isBoomerangWaypoint(point) && !supportsPlanningMotion(library, "boomerang")) return templates.forward;
  return Object.prototype.hasOwnProperty.call(point, "overrideCode")
    ? (point.overrideCode ?? "")
    : templates[isBoomerangWaypoint(point) ? "boomerang" : "forward"];
}

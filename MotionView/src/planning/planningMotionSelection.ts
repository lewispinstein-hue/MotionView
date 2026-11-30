import type {
  PlanMotionTemplates,
  PlanWaypointIndicatorIcon,
  PlanWaypointMotion,
} from "../state/models";
import { createPlanMotionId } from "./planningState";
import { planningMotionsForLibrary, supportsPlanningMotion } from "./planningTemplateCapabilities";
import type { PlanningTemplateLibrary } from "./planningTemplatePresets";
import { normalizePlanningMotionTimeout } from "./planningMotionTimeouts";
import {
  getMotionCode,
  getWaypointMotionGroup,
  MAX_WAYPOINT_MOTIONS,
  normalizeWaypointMotions,
} from "./planningMotions";

export interface PlanningMotionDraft {
  readonly id: string;
  readonly type: PlanWaypointIndicatorIcon;
  code: string;
  lockedDriveSide?: "left" | "right";
  timeoutMs?: number;
}

/** Modal-local selection; deselected drafts are retained until Confirm or Cancel. */
export class PlanningMotionSelection {
  readonly #templates: Readonly<PlanMotionTemplates>;
  readonly #drafts = new Map<PlanWaypointIndicatorIcon, PlanningMotionDraft>();
  readonly #motions: PlanningMotionDraft[];

  constructor(
    motions: readonly Readonly<PlanWaypointMotion>[] | undefined,
    templates: Readonly<PlanMotionTemplates>,
    private readonly library: PlanningTemplateLibrary = "custom",
  ) {
    this.#templates = { ...templates };
    this.#motions = planningMotionsForLibrary(normalizeWaypointMotions(motions), library).map((motion) => ({
      ...motion,
      code: getMotionCode(motion, templates),
    }));
    for (const motion of this.#motions) this.#drafts.set(motion.type, motion);
  }

  get motions(): readonly Readonly<PlanningMotionDraft>[] {
    return this.#motions;
  }

  get result(): PlanWaypointMotion[] {
    return this.#motions.map(({ id, type, code, lockedDriveSide, timeoutMs }) => ({
      id,
      type,
      ...(timeoutMs === undefined ? {} : { timeoutMs }),
      ...(type === "swing"
        ? { lockedDriveSide: lockedDriveSide ?? "left" }
        : {}),
      ...(code === this.#templates[type] ? {} : { overrideCode: code }),
    }));
  }

  isSelected(type: PlanWaypointIndicatorIcon): boolean {
    return this.#motions.some((motion) => motion.type === type);
  }

  toggle(type: PlanWaypointIndicatorIcon): boolean {
    if (!supportsPlanningMotion(this.library, type)) return false;
    const index = this.#motions.findIndex((motion) => motion.type === type);
    if (index >= 0) {
      if (this.#motions.length === 1) return false;
      this.#motions.splice(index, 1);
    } else {
      if (this.#motions.length >= MAX_WAYPOINT_MOTIONS) return false;
      const replacement = this.#motions.findIndex(
        (motion) =>
          getWaypointMotionGroup(motion.type) === getWaypointMotionGroup(type),
      );
      let draft = this.#drafts.get(type);
      if (!draft) {
        draft = { id: createPlanMotionId(), type, code: this.#templates[type] };
        this.#drafts.set(type, draft);
      }
      if (replacement >= 0) this.#motions.splice(replacement, 1, draft);
      else this.#motions.push(draft);
    }
    return true;
  }

  swap(): boolean {
    if (this.#motions.length !== 2) return false;
    this.#motions.reverse();
    return true;
  }

  setLockedDriveSide(id: string, side: "left" | "right"): void {
    const motion = this.#motions.find(
      (entry) => entry.id === id && entry.type === "swing",
    );
    if (motion) motion.lockedDriveSide = side;
  }

  updateCode(id: string, code: string): void {
    const motion = this.#motions.find((entry) => entry.id === id);
    if (motion) motion.code = code;
  }

  setTimeout(id: string, value: number | undefined): void {
    const motion = this.#motions.find((entry) => entry.id === id);
    if (!motion) return;
    const timeoutMs = normalizePlanningMotionTimeout(value);
    if (timeoutMs === undefined) delete motion.timeoutMs;
    else motion.timeoutMs = timeoutMs;
  }
}

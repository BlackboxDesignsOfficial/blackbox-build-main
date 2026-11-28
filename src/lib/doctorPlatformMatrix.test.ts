import { describe, expect, it } from "vitest";
import {
  DOCTOR_PLATFORM_MATRIX_ROW_IDS,
  buildDoctorPlatformMatrix,
  countDoctorPlatformMatrix,
  doctorPlatformCellStatusKey,
  doctorPlatformCellTone,
  normalizeDoctorPlatform,
} from "./doctorPlatformMatrix";

describe("normalizeDoctorPlatform", () => {
  it("maps mac aliases", () => {
    expect(normalizeDoctorPlatform("mac")).toBe("mac");
    expect(normalizeDoctorPlatform("macOS")).toBe("mac");
    expect(normalizeDoctorPlatform("darwin")).toBe("mac");
  });

  it("maps win / linux aliases", () => {
    expect(normalizeDoctorPlatform("win")).toBe("win");
    expect(normalizeDoctorPlatform("Windows")).toBe("win");
    expect(normalizeDoctorPlatform("linux")).toBe("linux");
  });

  it("unknown / empty → other", () => {
    expect(normalizeDoctorPlatform(null)).toBe("other");
    expect(normalizeDoctorPlatform("")).toBe("other");
    expect(normalizeDoctorPlatform("freebsd")).toBe("other");
  });
});

describe("buildDoctorPlatformMatrix", () => {
  it("returns all five rows in stable order", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "mac",
      cliFound: true,
      sandboxProfile: "workspace",
    });
    expect(m.rows.map((r) => r.rowId)).toEqual([
      ...DOCTOR_PLATFORM_MATRIX_ROW_IDS,
    ]);
    expect(m.platform).toBe("mac");
  });

  it("mac: seatbelt pass, overlay chrome", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "mac",
      cliFound: true,
      sandboxProfile: "strict",
    });
    const byId = Object.fromEntries(m.rows.map((r) => [r.rowId, r]));
    expect(byId.platform?.status).toBe("pass");
    expect(byId.cli_path_probe?.status).toBe("pass");
    expect(byId.sandbox_enforcement).toMatchObject({
      status: "pass",
      messageKey: "doctor.platformMatrix.msg.sandbox.macSeatbelt",
    });
    expect(byId.window_chrome).toMatchObject({
      status: "pass",
      messageKey: "doctor.platformMatrix.msg.chrome.macOverlay",
    });
    expect(byId.media_loopback?.status).toBe("pass");
  });

  it("windows: sandbox soft-fail warn when isolation requested", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "win",
      cliFound: true,
      sandboxProfile: "workspace",
    });
    const sandbox = m.rows.find((r) => r.rowId === "sandbox_enforcement");
    expect(sandbox).toMatchObject({
      status: "warn",
      messageKey: "doctor.platformMatrix.msg.sandbox.winSoftFail",
    });
    const chrome = m.rows.find((r) => r.rowId === "window_chrome");
    expect(chrome).toMatchObject({
      status: "pass",
      messageKey: "doctor.platformMatrix.msg.chrome.winFrameless",
    });
  });

  it("linux: landlock note when isolation requested", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "linux",
      cliFound: true,
      sandboxProfile: "read-only",
    });
    const sandbox = m.rows.find((r) => r.rowId === "sandbox_enforcement");
    expect(sandbox).toMatchObject({
      status: "pass",
      messageKey: "doctor.platformMatrix.msg.sandbox.linuxLandlock",
    });
    const chrome = m.rows.find((r) => r.rowId === "window_chrome");
    expect(chrome?.messageKey).toBe(
      "doctor.platformMatrix.msg.chrome.linuxFrameless",
    );
  });

  it("sandbox off → na (not requested)", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "win",
      sandboxProfile: "off",
    });
    const sandbox = m.rows.find((r) => r.rowId === "sandbox_enforcement");
    expect(sandbox).toMatchObject({
      status: "na",
      messageKey: "doctor.platformMatrix.msg.sandbox.off",
    });
  });

  it("does not invent CLI found", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "mac",
      // cliFound omitted
    });
    const cli = m.rows.find((r) => r.rowId === "cli_path_probe");
    expect(cli?.status).toBe("unknown");
    expect(m.rows.some((r) => (r.rowId as string) === "auto_update")).toBe(false);
  });

  it("cli missing → warn", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "linux",
      cliFound: false,
    });
    expect(
      m.rows.find((r) => r.rowId === "cli_path_probe")?.status,
    ).toBe("warn");
  });

  it("mediaLoopback false → warn without inventing pass", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "mac",
      mediaLoopback: false,
    });
    expect(
      m.rows.find((r) => r.rowId === "media_loopback"),
    ).toMatchObject({
      status: "warn",
      messageKey: "doctor.platformMatrix.msg.media.unavailable",
    });
  });

  it("other platform → unknown platform / chrome / media design", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "freebsd",
      cliFound: true,
      sandboxProfile: "workspace",
    });
    expect(m.platform).toBe("other");
    expect(m.rows.find((r) => r.rowId === "platform")?.status).toBe("unknown");
    expect(m.rows.find((r) => r.rowId === "window_chrome")?.status).toBe(
      "unknown",
    );
    expect(m.rows.find((r) => r.rowId === "sandbox_enforcement")?.status).toBe(
      "unknown",
    );
    expect(m.rows.find((r) => r.rowId === "media_loopback")?.status).toBe(
      "unknown",
    );
  });
});

describe("countDoctorPlatformMatrix / status helpers", () => {
  it("counts statuses", () => {
    const m = buildDoctorPlatformMatrix({
      platform: "win",
      cliFound: false,
      sandboxProfile: "workspace",
    });
    const c = countDoctorPlatformMatrix(m);
    expect(c.total).toBe(5);
    expect(c.warn).toBeGreaterThanOrEqual(2); // cli + sandbox
    expect(c.pass + c.warn + c.na + c.unknown).toBe(5);
  });

  it("maps status keys and tones", () => {
    expect(doctorPlatformCellStatusKey("pass")).toBe(
      "doctor.platformMatrix.status.pass",
    );
    expect(doctorPlatformCellStatusKey("na")).toBe(
      "doctor.platformMatrix.status.na",
    );
    expect(doctorPlatformCellTone("pass")).toBe("ok");
    expect(doctorPlatformCellTone("warn")).toBe("warn");
    expect(doctorPlatformCellTone("na")).toBe("na");
    expect(doctorPlatformCellTone("unknown")).toBe("unknown");
  });

  it("empty matrix counts zero", () => {
    expect(countDoctorPlatformMatrix(null)).toEqual({
      pass: 0,
      warn: 0,
      na: 0,
      unknown: 0,
      total: 0,
    });
  });
});

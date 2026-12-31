import { expect, modelId, navigate, open, pickerPopup, speechModel, test } from "./support";

test("tapping a choice picks it, with or without typing in the search box first", async ({ page }, info) => {
  test.skip(info.project.name !== "phone", "Needs a touch screen.");
  await open(page);
  await navigate(page, "Test services");
  const select = page.getByRole("region", { name: "Try a model" }).getByLabel("Model");
  const popup = pickerPopup(select);
  const option = (id: string) => popup.locator(`[role="option"][data-value="${id}"]`);

  await select.tap();
  await option(speechModel).tap();
  await expect(popup).toHaveCount(0);
  await expect(select).toHaveText(speechModel);

  await select.tap();
  await popup.locator(".model-group-label").first().tap();
  await expect(popup).toBeVisible();
  await popup.getByRole("combobox", { name: "Search" }).tap();
  await popup.getByRole("combobox", { name: "Search" }).fill(modelId);
  await option(modelId).tap();
  await expect(popup).toHaveCount(0);
  await expect(select).toHaveText(modelId);
});

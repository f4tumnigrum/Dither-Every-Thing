import { createCn } from "cn/config";

const textRoles = [
  "ui-nano",
  "ui-micro",
  "ui-caption",
  "ui-label",
  "ui-body",
  "ui-title",
  "content-small",
  "content-body",
  "heading-small",
  "heading",
  "code",
  "kbd",
];

export const cn = createCn({ extend: { classGroups: { "font-size": [{ text: textRoles }] } } });

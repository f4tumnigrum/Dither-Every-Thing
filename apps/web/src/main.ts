import "@dither/ui/globals.css";
import { mount } from "@dither/ui";
import { webPlatform } from "./platform";

const root = document.getElementById("root");
if (root !== null) {
  void webPlatform().then((platform) => {
    mount(root, platform);
  });
}

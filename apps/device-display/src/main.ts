import { mount } from "svelte";
import App from "./App.svelte";
import { BuddyService } from "./modules/buddy/services/buddy-service";
import { consumeDisplayToken } from "./modules/buddy/services/token";
import { HttpDisplayRepository } from "./modules/buddy/repositories/http-display";
import "./style.css";

const service = new BuddyService(
  new HttpDisplayRepository(),
  consumeDisplayToken(location, history),
);
mount(App, { target: document.getElementById("app")!, props: { service } });

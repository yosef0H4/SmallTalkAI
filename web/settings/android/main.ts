import { mount } from "svelte";
import Settings from "./Settings.svelte";
import "../src/app.css";
import "../src/classic.css";

mount(Settings, { target: document.getElementById("app")! });

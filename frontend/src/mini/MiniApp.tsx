import "./mini.css";
import { ToastStack } from "../components/ui";
import { MeshProvider } from "../store/MeshProvider";
import { MiniControlCenter } from "./MiniControlCenter";

export default function MiniApp() {
  return (
    <MeshProvider skipKeymap>
      <MiniControlCenter />
      <ToastStack compact />
    </MeshProvider>
  );
}

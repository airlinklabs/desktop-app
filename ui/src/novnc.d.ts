// noVNC ships no type declarations. We use its RFB class loosely in the screen pane.
declare module '@novnc/novnc' {
  const RFB: any
  export default RFB
}

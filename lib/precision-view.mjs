// For static glTF in Three.js. Rebuild from the unmodified loader result
// whenever the inspection point changes, before any world-space Float32 bake.
export function relativeView(root, camera, focus) {
  if (!focus?.isVector3 || !focus.toArray().every(Number.isFinite) ||
      !root?.isObject3D || !camera?.isCamera || camera.parent || root.parent) {
    throw new TypeError('Expected detached scene and camera and finite world-space Vector3');
  }
  root.traverse(node => {
    if (node.isSkinnedMesh || node.isInstancedMesh || node.morphTargetInfluences?.length ||
        node.matrixWorldAutoUpdate === false) {
      throw new Error('Unsupported dynamic or manually managed world transform');
    }
  });
  const scene = root.clone(true);
  const view = camera.clone(false);
  for (const object of [scene, view]) {
    if (object.matrixAutoUpdate) object.updateMatrix();
    object.matrixAutoUpdate = false;
    const m = object.matrix.elements;
    m[12] -= focus.x;
    m[13] -= focus.y;
    m[14] -= focus.z;
    object.position.set(m[12], m[13], m[14]);
    object.updateMatrixWorld(true);
  }
  return { scene, camera: view };
}

// Babylon.js static GLB root and a detached FreeCamera. Supply absolute
// world coordinates on every call. Moving a previous offset accumulates error.
export function babylonInspection(root, camera) {
  if (!root?.position || !camera?.position || root.parent || camera.parent ||
      root.isWorldMatrixFrozen || root.getScene() !== camera.getScene()) {
    throw new TypeError('Expected a movable GLB root and a detached camera in one scene');
  }
  const base = root.position.clone();
  const eye = camera.position.clone();
  function set(worldEye, focus) {
    if (![worldEye,focus].every(v=>v && [v.x,v.y,v.z].every(Number.isFinite)) ||
        root.parent || camera.parent || root.isWorldMatrixFrozen) {
      throw new TypeError('Invalid inspection frame');
    }
    const x=worldEye.x-focus.x, y=worldEye.y-focus.y, z=worldEye.z-focus.z;
    root.position.set(base.x-focus.x, base.y-focus.y, base.z-focus.z);
    camera.position.set(x,y,z);
    root.computeWorldMatrix(true);
    camera.getViewMatrix(true);
  }
  return { set, restore:()=>set(eye,{x:0,y:0,z:0}) };
}

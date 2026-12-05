/** The estate's shape. */
export interface EstateShape {
    seed: number;
    rooms: number;
    racksPerRoom: number;
    /** Servers per rack, ±2 by seed, at least 2; 2U each, at most 19 in a 42U rack. */
    serversPerRack: number;
    /** VMs per host, 1 to twice this less one, by seed. */
    vmsPerHost: number;
}
/** B13's estate: about 245 nodes on the physical floor and 770 on the hosts floor. */
export declare const B13_SHAPE: EstateShape;
/** B13's estate as a floor_model/1 document (JSON-ready). */
export declare function scaleEstate(over?: Partial<EstateShape>): Record<string, unknown>;

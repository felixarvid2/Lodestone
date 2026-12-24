(function(picker,secure){
    return function(cmd,el,id,type){
        if(cmd==="picker")return picker().defaultPick(el);
        if(cmd==="fileList")return picker().fileList(el);
        if(secure)return secure()(id,type);
    }
})
